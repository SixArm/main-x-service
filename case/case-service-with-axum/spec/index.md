# Case Service — Specification

> **Single source of truth.** Code conforms to this spec. Behavioural
> change = spec + code + test in one PR. Live work queue is §13.
>
> Sibling matcher: [case-matcher](../../case-matcher-rust-crate/spec/index.md).
> Sibling front-end: [case-front-end-with-svelte](../../case-front-end-with-svelte/spec/index.md).

## 1. Purpose and vision

A registry of governmental case records for the Main X Index family:
create/read/update/delete and detect duplicates with the canonical
case-matcher. Built on axa.

## 2. Scope

MVP: CRUD + Tantivy full-text/fuzzy/phonetic search + matching, with
validation, OpenAPI, audit, in-memory streaming, record merge,
field masking + audited GDPR export wired to the ABAC `mask` obligation
(§13 2026-08-02), and
offline PASETO v4 public token verification (Ed25519, via the
auth-service's published key). Deferred (§13): gRPC.
Authentication issuance is out of scope here — provided by the
central authentication-service; this service only verifies. Auth model
source of truth: [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)
(supersedes the prior RS256-JWT + JWKS model).

## 3. Stakeholders and users

Agency case-workers and data stewards curating cases; peer services; the
case front-end.

## 4. Glossary

- **case** — an open or historical matter handled by a public agency on
  behalf of one or more subjects (benefit claim, legal action,
  social-services referral, licensing application, complaint, appeal …).
- **pid** — public UUID of a case record.
- **data** — the full `Case` payload stored as JSONB.
- **subject** — an opaque involved-party identifier (e.g. a person pid).

## 5. Domain model

The API DTO is `case_matcher::Case`: `title`, `alternate_titles`,
`case_number`, `agency_id`, `agency_name`, `case_type`, `status`,
`priority`, `opened_date`, `subjects`, `keywords`, `identifiers`,
`same_as`, `in_language`. Enum unit variants serialise as bare
PascalCase strings; `Custom` as `{"Custom":"label"}`.

> **Partition rule — within-entity fields vs cross-service links.** The
> `Case` payload's own fields (`subjects`, `identifiers`, `same_as`, …)
> are within-entity and ARE matcher signals. Cross-service
> `entity_links` (§8.6 — the `subject_of` / `about` edge from a case to a
> person) are **entirely separate**: they are NOT stored in the `Case`
> payload, NOT routed to the matcher, and NOT a match signal. The
> matcher scores two cases' *sameness*; "case is about this person" is
> not sameness evidence. Any future matching adapter MUST NEVER project
> `entity_links` into the matcher input. See
> [cross-service linking §7](../../../agents/share/cross-service-linking.md).

## 6. Functional requirements

1. `POST /api/cases` — create; `title` required, `opened_date` (if
   present) ISO-8601 `YYYY` / `YYYY-MM-DD`, identifier values non-blank,
   `subjects` / `keywords` entries non-blank; `422` on any problem, all
   reported together — also enforced on update. Rules in
   [`src/validation.rs`](../src/validation.rs).
2. `GET /api/cases` — list active, newest first, `{pid, title}`.
   `GET /api/cases/search?q=` — Tantivy full-text search over title,
   alternate titles, agency name, identifiers, keywords, and subjects
   (`?fuzzy=true` for typo tolerance, `?phonetic=true` for Soundex; blank
   `q` → `400`; an unavailable index → `503`).
   **Paging (both, `axa::cursor_pagination`).** `?limit=` sets the page
   size (default 100 for the list, 50 for search; at most 500) and
   `?cursor=` names the next page. The body stays a bare JSON array;
   while more rows follow, the response carries `Link: <…&cursor=…>;
   rel="next"`, and the last page has none. There is **no total** — no
   `X-Total-Count`, `X-Limit` or `X-Offset` — and no `?offset=`. A
   `limit` that is `0`, not a number, or above 500 is a `422` (never
   clamped), and so is a cursor this service did not sign for this
   exact query. A cursor is signed with `CURSOR_KEY` (at least 32
   bytes): required in production, where every replica must share it;
   elsewhere an unset key is random per process, so cursors stop
   working across a restart. Because a position comes only from a
   signed cursor, deep paging means walking every page before it, which
   replaces the old offset bound (SEC-G7). Whether more rows follow is
   decided on the fetched batch — the table rows, or the index hits
   before they resolve — **before** SEC-G3 concealment drops rows the
   caller may not read, so a short page never ends the walk early and
   the `Link` never depends on what the caller is allowed to see.
3. `GET /api/cases/{pid}` — return the stored `Case`, unless the
   record-level ABAC decision carries the **`mask` obligation**
   (`mask_case`, §9), in which case the masked view (§6.13) is
   returned instead.
   The mask applies for any mask obligation. This service has one mask
   and no field groups, so `mask:<group>` and a malformed `mask:` mean
   the full mask rather than none (`auth::is_masked`).
4. `PUT /api/cases/{pid}` — replace the payload (`422` on any validation
   problem).
   Written only to a live record: if a delete or an erasure commits after this
   request read it, the answer is `404` and nothing is written. FHIR
   `PUT` is the same. A caller for whom the case is masked is refused
   (`403`, §9).
5. `DELETE /api/cases/{pid}` — soft-delete.
6. `POST /api/cases/match` — rank an explicit `{query, candidates}` set
   (no persistence).
7. `POST /api/cases/check-duplicates` — match a query against stored
   cases; return those above threshold, ranked. Each hit carries the
   matcher's **match evidence** (`evidence`: `weight_bits`,
   `fields_compared`, `contradictions`, `strength`, `components` —
   [`agents/share/match-evidence.md`](../../../agents/share/match-evidence.md)),
   computed with the service's cached title frequencies (§6.16). A
   candidate the caller may read only masked carries the aggregate only
   (`contradictions` and `components` emptied, §6.15), and a concealed
   one is omitted as before. `POST /api/cases/match` returns the
   matcher's `MatchResult`, which carries `evidence` too (no
   frequencies: it scores caller-supplied candidates, not the registry).
   There is no create-time duplicate check on `POST /api/cases`, so
   there is no `409` body to carry evidence.
8. `POST /api/cases/merge` — fold a duplicate into a survivor (union
   fields, former-title alias, soft-delete the duplicate, `merge_records`
   history, `Merged` event); `422` equal pids, however each is spelled,
   `404` unknown. The merge runs in one transaction: it locks both rows,
   in pid order, before it reads the payloads it folds and takes the
   record-level decision, so an edit that commits first is in the merged
   record, and a case deleted while the merge waited is a `404`. The
   `merge_records` row commits with the merge: if it cannot be written,
   nothing is merged. A `DELETE` likewise writes only a live row, and one
   that lost a race is a `404` with no second event or audit row.
   `GET /api/cases/merges/recent` — merge history. The merge writes
   **two** audit rows: a `merged` action against the survivor pid (with
   the merged payload as its `new` value) and a `merged_into` action
   against the duplicate pid (recording that it was folded away); it
   publishes a `Merged` event for the survivor and a `Deleted` event for
   the duplicate. The `Merged` envelope carries `merged_from`, the
   duplicate's pid.
9. `GET /api/cases/audit/recent` + `/{pid}/audit` — audit-log query;
   `GET /api/cases/events/recent` — in-memory event stream. Each
   create/update/delete writes one `audit_logs` row and publishes a
   `created`/`updated`/`deleted` event; a merge writes two audit rows
   (`merged` on the survivor, `merged_into` on the duplicate — see §6.8)
   and publishes a `merged` event for the survivor plus a `deleted`
   event for the folded-away duplicate. Audit actions across the surface:
   `created`, `updated`, `deleted`, `merged`, `merged_into`.
   An audit `snapshot` and a merge row's `transferred` are whole case
   payloads, so with `CASE_REQUIRE_AUTH` on `audit/recent`,
   `/{pid}/audit` and `merges/recent` return them as `null` where the
   caller's record-level read of the case is masked or denied (for a
   merge row, of either case). The row itself is still listed. A deleted
   case is decided on the attributes its row still holds.
   An event carries the case's title, so with `CASE_REQUIRE_AUTH` on
   `events/recent` leaves out every event about a case the caller may not
   read, and blanks `name` where it may read the case only masked. A
   deleted case is decided as above. An event whose case cannot be decided
   on is left out for every caller: the case has no row, its payload cannot
   be read, or it was erased, which destroys its classification too. The
   filter runs on the 100 latest events with one lookup, so a caller may get
   fewer than 100. With enforcement off the feed is unchanged.
10. `GET /api/cases/whoami` — echo verified bearer-token claims (`401`
   without a valid token); proves offline PASETO verification.
11. `GET /api-docs/openapi.json` + `GET /swagger-ui` — OpenAPI 3
   document and a Swagger UI page rendering it.
12. `GET /metrics.prom` — Prometheus metrics in text-exposition format
   (`text/plain; version=0.0.4`), mounted at the **root** (not under
   `/api`) and public even under blanket enforcement. Exposes four CRUD
   counters (`case_created_total`, `case_updated_total`,
   `case_deleted_total`, `case_merged_total`) incremented on each
   create / update / delete / merge success, plus an `http_requests_total`
   counter vec (`method`/`path`/`status`). Registry + render live in
   [`src/metrics.rs`](../src/metrics.rs); the handler is
   [`controllers/metrics.rs`](../src/controllers/metrics.rs).
13. `GET /api/cases/{pid}/masked` — the **masked view**: `subjects`,
    `identifiers`, `same_as`, and `case_number` redacted (`mask_case`,
    §9); the descriptive shell (`title`, `case_type`, `status`, …)
    untouched. Regardless of the caller's policy — distinct from the
    `mask` obligation on `GET /{pid}` (§6.3), which is the deployment
    deciding what a caller may see; this is a caller *asking* for the
    redacted form. `404` for an unknown `pid`.
14. `GET /api/cases/{pid}/export` — **GDPR right-of-access** export: an
    envelope of `{entity, pid, exported_at, masked, record, note}`.
    **Every export is audited** via the existing
    `disclosure::action::EXPORT` (HIPAA §164.528), the same accounting
    `GET /{pid}` feeds — extracting a case is itself a compliance event
    whether or not it is masked. A caller whose record-level ABAC
    decision carries the `mask` obligation gets the redacted record and
    `masked: true` — an access request answered with redactions must
    never look like a complete answer. `404` for an unknown `pid`; `503`
    when the export could not be recorded on the audit trail
    (`CASE_AUDIT_FAIL_CLOSED`).
15. **Match evidence on masked or concealed paths.** Evidence holds
    component names and bits, never field values — but on a case the
    names alone disclose what a masked view hides: a
    `contradiction:identifier:docket` term says the hidden case holds a
    docket, and a `subjects` or `case_number` term says the hidden
    subjects or case number were compared. So wherever a caller may read
    a case only masked (the `mask` obligation) or not at all, its
    evidence is reduced to the aggregate — `weight_bits`,
    `fields_compared`, `strength` kept; `contradictions` and
    `components` emptied (`redact_evidence`). This applies to
    `check-duplicates` hits, and to review-queue items (list, decision,
    `deduplicate` response) when **either** case of the pair is masked,
    concealed, or no longer readable. With enforcement off
    (`CASE_REQUIRE_AUTH` unset) nothing is redacted, the same posture as
    every other read path. The aggregate discloses no more than the
    score already does.
16. **Value frequencies.** The title is this matcher's frequency
    component (`FREQUENCY_COMPONENTS = ["title"]`, match-evidence.md §7):
    agreeing on a template title such as "Housing Benefit Claim" proves
    less than the table's average `u`. `src/frequencies.rs` counts each
    active case's title in the matcher's own key form (`frequency_key`)
    and divides by the population, giving a `FrequencyTable`. Below
    `MIN_FREQUENCY_POPULATION` (1 000) records it is `NoFrequencies`, a
    share from a small population being noise. The batch `deduplicate`
    builds one from the cases its scan loaded. `check-duplicates` and the
    bulk-import duplicate check use a process-wide cached table, scanned
    page by page (`FREQUENCY_SCAN_PAGE` 1 000) and capped at
    `FREQUENCY_SCAN_CAP` (200 000) — above the cap the table is a sample
    of the most recent cases. It is rebuilt **lazily on use** when older
    than 10 minutes: the first use after boot builds it inline (one
    bounded scan); a later use that finds it stale gets the stale table
    at once and starts one background rebuild. A failed scan falls back
    to `NoFrequencies` rather than failing the request.
17. **Batch deduplicate, review queue, and the auto-merge gate.**
    `POST /api/cases/deduplicate` stores each pair above threshold in
    `review_queue` with its match evidence. A pair is marked
    `automerged` only when its score is at least `auto_merge_threshold`
    (request field, default `0.95`) **and** its evidence strength is
    `proven` (`auto_merge_allowed`, match-evidence.md §4). A
    `consistent` pair — nothing contradicts, nothing proves, such as two
    appeals filed under one template title — and a `contradicted` one —
    two different dockets, or two case numbers within one agency — stay
    `pending` whatever their score. `automerged` is a mark: no merge is
    executed anywhere in this service, the batch scan included, so
    there is no executed merge to gate beyond the mark. A re-scan
    refreshes a stored pair's score and evidence but never its status
    (a decided pair keeps its decision; a `pending` pair stays
    `pending`). `GET /api/cases/review-queue` returns each item's
    `evidence` (`null` for a row queued before evidence was recorded).

### Batch deduplication coverage (`tasks.md` AUD-M19)

A request takes up to `limit` records (1 to 1,000, default 1,000) as scan
probes, newest first, and compares each with its search candidates anywhere
in the registry, so `all_pairs_compared` is always `false`. While records
are left the response MUST carry `next_after`, which `after` continues from
(AUD-M22). Calling until `next_after` is absent takes every
record active throughout as a probe. A `limit` out of range or an unknown
`after` is a `422`. An unavailable search index is a `503`. A `deduplicate` response MUST say how much was
covered: `all_records_scanned` (every active record was loaded as a scan
probe) and `all_pairs_compared` (every pair of active records was scored). A
run with either `false` does not show that the registry has no other
duplicates. No total is returned (`agents/share/restful.md`).

## 7. Non-functional requirements

controller-style; Postgres persistence; deterministic matching via the
embedded library; soft-delete with audit-friendly timestamps.

**Configuration (environment).** PASETO keys / verification:
`CASE_PASETO_KEYS_URL` (optional URL of the auth-service's published key
set, e.g. `https://auth…/.well-known/paseto-keys`; set ⇒ fetched over
HTTP **once at boot** in `App::after_routes` via `auth::init` /
`Verifier::from_paseto_keys_url` — on success the fetched key set wins
over `CASE_PASETO_KEYS`, on failure the service logs a warning and falls
back to the env path, so it always boots; no refresh loop — a
rotation-triggered refetch is a future item, §16), `CASE_PASETO_KEYS`
(the auth-service's published Ed25519 public-key set;
absent ⇒ empty key set, all tokens rejected), `CASE_TOKEN_ISSUER`
(default `authentication-service`), `CASE_TOKEN_AUDIENCE` (default
`main-x-service`). Access control:
`CASE_REQUIRE_AUTH` — blanket-enforcement flag, parsed leniently
(`1`/`true`/`yes`/`on`, case-insensitive ⇒ on; unset/blank/other ⇒ off),
**off by default** (see §9); `CASE_ABAC_POLICY` (inline JSON) /
`CASE_ABAC_POLICY_FILE` (path) — the ABAC authorization policy
evaluated inside the guard (see §9; unset or unparsable ⇒ warn-log +
the built-in default policy — read allow / mutation deny — so the
service always boots; read once per process, restart to change).
Durable event bus ([`agents/share/event-bus.md`](../../../agents/share/event-bus.md)
§7): `CASE_EVENT_TRANSPORT` (default `memory`) — `memory` ⇒ the
process-wide ring buffer (Phase 1; no DB, no tx — today's behaviour);
`outbox` ⇒ the transactional outbox (Phase 2): every CRUD/merge handler
writes one `event_outbox` row **on the same transaction** as the entity
mutation, so the change and its event commit or roll back together;
unrecognised value ⇒ `memory` (fail-safe), read once at boot and cached.
`CASE_EVENT_RELAY` (default off; `1`/`true`/`yes`/`on`) — enable the
Phase-3 outbox **relay** background loop (drains unpublished
`event_outbox` rows to a sink, stamps `published_at`, purges old rows);
a no-op unless `CASE_EVENT_TRANSPORT=outbox` **and** this flag is on, so
the default `memory` transport never starts it.
`CASE_EVENT_RELAY_INTERVAL_SECS` (default `5`, floored at `1`) — the
relay poll interval. `CASE_EVENT_RETENTION_DAYS` (default `7`) — outbox
row TTL, **enforced by the relay**: it periodically deletes rows with
`published_at < now() - INTERVAL '<n>'` (§3). Plus axa's own
`DB_URL` etc.

### Search catch-up (`tasks.md` AUD-G9)

The index write runs on a blocking thread (`spawn_blocking`), never on the
async runtime, so a slow write cannot hold up a request waiting for a
database connection.
A request's own index write (create, update, delete, merge, erasure) does
the same, and the response waits for it (AUD-M21).

Each replica keeps its own index. A write the replica missed, or one made by
another replica or in SQL, MUST reach it without a rebuild, normally within
5 seconds: undeleted cases are indexed again and deleted ones removed.
A change that commits late MUST still be read, and a failed index write MUST
NOT move the replica's cursor past it. A payload that cannot be read is
removed from the index, logged and counted, and MUST NOT hold the cursor back.

A trigger records in `case_search_changes` the writing transaction's
id and time on every `cases` write. The time is kept there because no
statement advances `cases.updated_at`. `search_sync::spawn` reads
changes in `(change_xid, pid)` order and saves its cursor in
`.search_sync_watermark.json` inside `CASE_SEARCH_INDEX_PATH`, never
past the oldest transaction running when the pass began. A cursor ahead of the
database (a restore or a new cluster) is discarded, and ids carried over by a
logical restore are re-stamped. A replica with no cursor reads every
case. `GET /metrics.prom` reports
`case_search_index_lag_seconds`,
`case_search_index_pending_records`,
`case_search_index_failures_total` and
`case_search_sync_batches_total`.

`CASE_SEARCH_SYNC_INTERVAL_MS` (default `1000`; `0` turns catch-up
off) and `CASE_SEARCH_SYNC_BATCH_SIZE` (default `200`, at least 1) set
the pace. An invalid value stops the boot. Erasure reaches other replicas the
same way, since it writes the row.

Case data is personal, and a payload parse error can quote it, so catch-up
logs an unreadable record by `pid` only.

### Request metrics

Every answer MUST be counted in `http_requests_total` on
`GET /metrics.prom`, labelled `method`, `path`, `status`, where `path` is the matched route
template, or `unmatched`: never a raw path. Refusals, rate limits,
timeouts and caught panics count too.

### Outbox metrics

`GET /metrics.prom` MUST report the event outbox, whether or not a relay
runs: `case_outbox_pending` (unpublished rows, counted up to 100000),
`case_outbox_oldest_pending_age_seconds`, `case_outbox_sample_ok` (0 when
the backlog could not be read within two seconds) and
`case_outbox_send_failures_total` (failed sends by this process's relay).
A failed read MUST NOT fail the scrape.

## 8. Architecture

axa `App` (`src/app.rs`) registers the cases controller. One `cases`
table stores `pid` + denormalised `title` + the full `Case` JSONB
`data`. Matching calls `case-matcher` directly on the deserialised
payloads — no adapter.

### 8.6 Cross-service entity links (write side)

Per [cross-service linking](../../../agents/share/cross-service-linking.md),
the Case Service originates outbound cross-service edges to records in
sibling services without calling the target service. The full topology —
shared `EntityRef` URN format, the read-model aggregator, integrity
lifecycle, governance, and the edge-kind registry — is fixed in that
shared doc; this section documents only the **write side that the Case
Service owns**.

Case owns this outbound edge kind in v1
([cross-service linking §9](../../../agents/share/cross-service-linking.md)):

| Kind | From → To | Direction | Card. | Temporal | Sensitivity |
|---|---|---|---|---|---|
| `subject_of` / `about` | case → person | directed | M:N | sometimes (`valid_from`/`valid_to`) | **high** — the edge asserts a person is the subject of a government case (§12) |

Outbound edges are stored in a dedicated `entity_links` table
(§10, migration `m20220101_000004_entity_links`), **separate** from the
within-entity `Case` payload (the partition rule, §5). Per
[cross-service linking §4.1](../../../agents/share/cross-service-linking.md),
each row carries `from_pid` (the local case), `kind`, `to_ref` (the
target `EntityRef` URN, e.g. `person:0c4f…`), optional `role`,
`confidence`, `provenance`, and `valid_from`/`valid_to`, with a soft
`deleted_at` and the idempotent `UNIQUE (from_pid, kind, to_ref,
valid_from)` upsert key.

REST surface (three endpoints under the existing case resource,
mirroring the controller style above):

| Method | Path | Purpose |
|---|---|---|
| `POST` | `/api/cases/{pid}/links` | Create / upsert an outbound edge; emits `linked` |
| `GET` | `/api/cases/{pid}/links` | List this case's outbound edges |
| `DELETE` | `/api/cases/{pid}/links/{id}` | Soft-delete an edge; emits `unlinked` |

The write path is **optimistic**:

**Link:** HTTP POST `/api/cases/{pid}/links` → authorise (§9) →
validate edge kind + `to_ref` → lock the live case row (`404` if it was
just deleted or erased) → upsert into `entity_links` → publish
`linked` event → audit → Response. No cross-service call, so latency and
availability are unaffected by the target service's state.

**Merge:** a case merge moves the merged case's live edges to the
survivor in the merge transaction
([cross-service linking §5.3](../../../agents/share/cross-service-linking.md)),
auditing each and emitting `linked` or `unlinked`. Each event is labelled
with the title of the case whose `pid` it carries.

**Erase:** an erasure (§12.0.1) withdraws every live edge of the case,
clears the free-text `role` of all its edges, and emits `unlinked` for
each edge withdrawn, then `deleted` if the case was still live. Without
those events the aggregator would keep showing the person as the subject
of the case.

**Unlink:** HTTP DELETE `/api/cases/{pid}/links/{id}` → authorise →
soft-delete the row (`deleted_at`) → publish `unlinked` event → audit →
Response. An edge already withdrawn is a `404` and emits nothing.

The `linked` / `unlinked` events are two new `kind` values on the
**existing** event envelope and reuse the same `EventPublisher` / outbox
path — no new transport
([cross-service linking §4.2](../../../agents/share/cross-service-linking.md)).
The envelope's `entity`/`pid` are the **from** (case) side; the edge
detail (`edge_id`, `from_ref`, `to_ref`, `edge_kind`, `role`,
`confidence`, `provenance`, `valid_from`/`valid_to`) rides in `data`.
Verification status (`unverified` / `verified` / `dangling`) is not
returned here — it is the aggregator's read-model concern.

Cross-service links are never read by the matcher (the partition rule,
§5; [cross-service linking §7](../../../agents/share/cross-service-linking.md)).

### 8.7 Bulk import / export

**Status: landed (BLK-5, 2026-08-03).** The uniform async, job-based
bulk contract is fixed family-wide in
[bulk import / export](../../../agents/share/bulk-import-export.md)
(execution model on the axa `worker` feature, the `bulk_jobs` table,
the five endpoints, import dedupe semantics, the per-row error report,
and the export privacy/audit posture). This section declares what the
Case Service differs on (per
[bulk import / export §10](../../../agents/share/bulk-import-export.md))
and records the scope this rollout deliberately did not cover.

**Formats: JSONL + CSV only.** No Parquet and no S3 artifact store in
this rollout — those were person-specific extras (its BLK-3/BLK-4)
built *after* CSV/review-routing, and this task's dependency was only on
the CSV/review-routing steps (BLK-1/BLK-2). `src/bulk/store.rs`'s
`ArtifactStore` trait is nonetheless **async** (care-pathway's shape,
not person's original synchronous one) specifically so a future S3
rollout is additive rather than a breaking signature change; asking for
`s3` today (`CASE_BULK_ARTIFACT_BACKEND=s3`) is a clear, named error,
never a silent fallback to local disk.

**Stable key(s) for upsert (import idempotency).** A row upserts in
place when it carries a key that uniquely identifies an existing case;
otherwise it runs duplicate detection (the same search-blocked
`case-matcher` path `check-duplicates` uses, with the same cached title
frequencies, §6.16) and routes a likely duplicate to the review queue
with `provenance = import`, storing the pair's match evidence with it.
An import never marks a pair `automerged`: it is queued `pending`
whatever its evidence strength. Keys, in priority order:

1. **Agency-scoped case number** — the `(agency_id, case_number)` pair,
   both present and non-blank. A case number is unique only *within* its
   agency (case-matcher's own deterministic short-circuit), so the pair
   is the key — never `case_number` alone, and never `agency_id` alone.
2. **`pid`** — the case's public UUID, when the bulk row names one. This
   is what makes re-importing an *export* (which always carries pids)
   idempotent even for a case with no case number recorded.

Unlike the person reference implementation's stable key, there is
**no third, deterministic-identifier tier** (an earlier planning draft
of this section proposed one, keyed on `identifiers` schemes
`Docket`/`ExternalCaseId`/`Uri`/`Uuid`) — it was dropped as out of this
task's bound rather than built partially; a future rollout can add it
as a policy decision, not a technical blocker.

`case_matcher::Case` carries **no `pid` field of its own** — the bulk
wire type (`src/bulk/row.rs::BulkCaseRow`) wraps it with an out-of-band,
genuinely optional `pid: Option<Uuid>` (`#[serde(flatten)]`, no
fabricated default), so a JSONL/CSV row reads as `{"pid": "...",
"title": "...", …}`. This is a deliberate simplification versus
person's own stable-key module: because `pid` has no fabricated serde
default, "no pid given" and "pid present" are never ambiguous, so there
is no need for person's raw-line `row_has_explicit_id` byte-sniff.

`same_as` URL overlap is a matcher short-circuit but is **not** used as
a bulk upsert key (it is a sameness signal, not a stable record
identity); keyless rows fall through to duplicate detection.

**CSV column set + flattening** (per
[bulk import / export §5](../../../agents/share/bulk-import-export.md);
JSONL is the lossless reference — prefer it when fidelity matters):

- **Scalar columns** (one each): `pid` (the wire envelope's field, not
  part of `Case`), `title`, `case_number`, `agency_id`, `agency_name`,
  `opened_date`.
- **`case_type` / `status` / `priority` are JSON-encoded, not
  scalar** — each is an enum carrying a data-bearing `Custom(String)`
  variant, which `serde` externally tags as a JSON *object*
  (`{"Custom":"foo"}`) rather than a bare string; a plain scalar cell
  could not distinguish a unit variant's name from a `Custom` payload,
  or round-trip the object shape at all. This is a deliberate departure
  from an earlier planning draft of this section (and from person's
  `gender`, whose enum has no data-bearing variant) that listed them as
  plain scalar columns.
- **Arrays / arrays-of-objects → a single JSON-encoded cell each**:
  `alternate_titles`, `subjects`, `keywords`, `identifiers`
  (`[{scheme,value}, …]`), `same_as`, `in_language`.
- `case_matcher::Case` has **no single nested object** needing dotted
  columns the way person's `name` or organization's `address` do.
- **Cross-service `entity_links`** (the `subject_of` / `about` edges,
  §8.6) are **not** part of the `Case` payload export; per
  [bulk import / export §9](../../../agents/share/bulk-import-export.md)
  they are an **optional separate** link-import/export job (not built
  here) and, being the highest-governance kind (§12.1), are never
  bundled into the default case export.

**Export sensitivity — PROMINENT (cases are personal/sensitive
government data; ties to [§12](#12-compliance)).** A bulk extract of
case data is itself a compliance event (HIPAA / NHS / GDPR), so export
is governed more strictly than for non-personal entities:

- **Masked by default, reusing the existing masking, not a new
  rule.** The overview capability matrix's "Privacy masking module
  (`src/privacy`)" column marks case **absent**, and that is accurate
  for a *dedicated module* — but masking logic already existed, inline
  as `controllers::cases::mask_case` (the function behind
  `GET /{pid}/masked` and the masked branch of `GET /{pid}/export`).
  Bulk export's default `masked` profile calls this exact function on
  every exported record (redacting `subjects` / `identifiers` /
  `same_as` / `case_number`) rather than inventing a second redaction
  rule as a side effect of this task.
- **Full / unmasked export requires elevated authorisation** — the
  caller must clear `authorize_record(…, Action::Destructive, …)`
  (mirroring the person reference implementation's export-elevation
  gate), checked **synchronously at submission time** against the live
  caller. `include_soft_deleted` defaults `false` and, like person's
  reference implementation, is rejected as not-yet-supported rather
  than silently leaking or ignoring the flag.
- **Record-level decisions.** A job acts with its submitter's rights on
  each stored case; with `CASE_REQUIRE_AUTH` off nothing changes. The
  claims verified at submission are kept in `bulk_jobs.params.caller`,
  without the session id and display name, and no endpoint returns them.
  - An **import** row whose stable key names a stored case takes the
    decision `PUT` takes on it (§9: `write`, and not masked for the
    submitter), on the row locked for the write, and in a dry run too. A refusal is an error-report row with code `forbidden`,
    without the policy's reason; the other rows still load.
  - An **export** leaves out a case the submitter may not read and masks
    one it may read only masked, whatever `masking_profile` asked for. This
    applies to every row the export selects, so it will apply to
    soft-deleted rows if `include_soft_deleted` is ever supported. The
    decision comes after `limit` and `offset`, so an export may hold fewer
    than `limit` rows. A case whose payload cannot be read is left out.
  - A job with no submitter recorded, as one queued before this was added,
    may replace no stored case and exports nothing while enforcement is on.
  - The policy is the one in force when the job runs; the submitter's
    attributes are those of its token at submission.
- **Every export is audited, unconditionally, and the audit write
  gates delivery (SEC-B8).** Unlike the opt-in, default-off
  `CASE_AUDIT_READS` read-auditing this crate already had (§12.0's
  `compliance::disclosure` module), a bulk export's audit row is always
  written via `models::audit_logs::Model::record` — actor, filter,
  format, row count, masking profile, timestamp — even for a zero-row
  export, and the write is recorded **before** the job is marked
  `completed`: a failed audit write fails the whole job (no
  `download_url` is ever surfaced for an unaccounted-for export). An
  **import**'s job-level audit row, by contrast, stays best-effort
  (logged on failure, never blocks the job) — every row it writes
  already carries its own per-row audit from
  `streaming::create_and_emit`/`update_on`, so a failure to write
  the *summary* row does not by itself leave anything unaccounted for.
- **Filtered, not all-or-nothing** — exports reuse the existing title
  search / list query, so they are scoped. The single-subject special
  case (filter = one `pid`) is the per-case GDPR export
  (`GET /{pid}/export`), unchanged by this work.

**Concurrency (SEC-B3, closed 2026-11-08).** Two concurrent importers
of the same stable key produce exactly one record. The per-row upsert
(`bulk::pipeline::import_upsert`) runs on one transaction that first
takes `pg_advisory_xact_lock(hashtext('case' || ':' || key))`, `key`
being a JSON rendering of the stable key (`(agency_id, case_number)`,
then `pid`), then looks the key up and writes through
`streaming::create_on` / `update_on`, which run on that same
transaction. Under the `outbox` transport the outbox and audit rows are
on it too, so the row, its event and its audit row commit with the
lock still held; the memory-transport event, the best-effort audit row
and the search index follow the commit (`streaming::AfterCommit`). A
second importer of the key waits for the first to commit, then finds
its row and updates it in place. The lock spans the whole
find-then-write, which is what a lock around the read alone would not
have done. Person's bulk path is the reference; this one holds the lock
on the write's own transaction rather than a separate guard
transaction. Sequential idempotency is still pinned by
`import_is_idempotent_on_the_agency_case_number_key` (§11), and the
concurrent case by `bulk::pipeline::stable_key_lock_tests::
two_upserts_of_one_stable_key_give_one_row`.

**New tables.** `bulk_jobs` (modelled on care-pathway's own `bulk_jobs`
migration, which is closer to this crate's layout than person's) and —
new to this crate — `review_queue` (modelled on
organization's, with `provenance` in the initial schema rather than a
follow-up migration, since there was no pre-existing table to keep
backward-compatible).

**A bulk job is its submitter's own** while enforcement is on.
`GET /import/{id}` and `GET /export/{id}` answer `404` to anyone but the
job's submitter (its `actor`) or a caller allowed a `destructive` action on
no particular record, which the built-in policy grants `access=admin` and
`svc=true`. `GET /bulk-jobs` lists the caller's own jobs, or every job to
such a caller; `limit` counts only what is listed. A job with no submitter
recorded is nobody's own.

**An `Idempotency-Key` is its sender's own**, enforcement on or off. It
names a job among those the same `actor` submitted, so an equal key from
another caller starts another job. Submits with no token share one scope.
The unique index is on `(entity, kind, actor, idempotency_key)` (migration
`2026122400000001_bulk_jobs_key_per_actor`); going down, the oldest job
keeps a key several callers used and the others lose theirs.

**Lost jobs (`src/bulk/reconcile.rs`).** A worker process
reconciles `bulk_jobs` with `axa_queue` at start and every five minutes, linking
them by the queue row's `name` and `args->>'job_id'`. A `queued` or `running` job
moves to `failed` when no queue row for it is alive and either one has `failed`,
or it has none and has not changed for 15 minutes (the row commits before the job
is queued). See
[bulk import/export §3](../../../agents/share/bulk-import-export.md).

## 9. API surface

See §6. Raw axa JSON. `404` for unknown `pid`; `422` for a validation
failure (blank `title`, malformed `opened_date`, blank identifier value,
or blank `subjects` / `keywords` entry — family convention, via
`Error::CustomError(StatusCode::UNPROCESSABLE_ENTITY, …)`, with every
problem reported in one body); `400` for a malformed body.

**Authentication / blanket enforcement.** Offline PASETO v4 public token
verification (Ed25519; `src/auth.rs`, embedding `authentication-verifier`)
underpins the `AuthUser` / `MaybeAuthUser` extractors. When
`CASE_REQUIRE_AUTH` is on,
an Axum `from_fn` middleware wired in `App::after_routes` (delegating to
the pure `auth::enforce(require_auth, method, path, headers, verifier,
policy)`) rejects
every non-public request lacking a valid bearer token with `401`;
`/_health/live`, `/_health/ready`, `/_health/startup`, `/api-docs/openapi.json`, `/swagger-ui*` and
`/metrics.prom` stay public. The flag is read once per process and the layer is always wired,
so it is a near-noop when off. Enforcement is **off by default**;
because case data is personal data, this blanket gate is the
access-control boundary in front of the case API once activated (an
operations decision taken with the family SSO rollout). The contract is
the family-wide [`agents/share/jwt-enforcement.md`](../../../agents/share/jwt-enforcement.md);
the credential is now a PASETO token per
[`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)
(source of truth; supersedes the RS256-JWT model).

**Authorization (ABAC).** Inside the same guard — so only when
`CASE_REQUIRE_AUTH` is on — a verified token is authorized by
**attribute-based access control** per
[`agents/share/authorization-attributes.md`](../../../agents/share/authorization-attributes.md):
the request's action is derived from the HTTP method plus this crate's
destructive named POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES` — `/merge`,
`/deduplicate`, `/import`; the latter two ahead of the dedup-scan and
bulk-import features), and the shared engine in
`authentication-verifier` 0.3 evaluates the policy over the token's
`attrs` claim, first-match-wins. Configure with `CASE_ABAC_POLICY`
(inline JSON) or `CASE_ABAC_POLICY_FILE` (path); unset or unparsable ⇒
warn-log + the built-in default policy (any authenticated subject
reads; `access=write` writes; `access=admin` adds DELETE/merge;
`svc=true` does everything). `401` = missing/bad credential; `403` =
valid credential, policy denied (the body names the deciding rule).
Because case data is personal data, deployments can express e.g.
department or **purpose-of-use** scoping as configured policy rules
over the same `attrs` claim — configuration, not code.

**Record-level authorization (delivered).** Beyond the coarse blanket
guard, the single-case handlers `GET`/`PUT`/`DELETE /api/cases/{pid}`
run a **second, finer** ABAC pass after loading the record, per
[`authorization-attributes.md`](../../../agents/share/authorization-attributes.md)
§9. `auth::case_resource_attrs` derives the case's classification fields
into resource attributes — `resource.case_type`, `resource.status`,
`resource.priority` (lowercase tokens, e.g. `investigation`, `closed`,
`high`) — and `auth::authorize_record` calls the verifier 0.4
`Policy::evaluate_with_resource` (gated on `CASE_REQUIRE_AUTH`, so it is
a no-op when enforcement is off). A deployment can then write, as
policy, e.g. "deny `write` when `resource.status=closed` unless
`access=admin`" or "deny `read` when `resource.case_type=investigation`
unless `dept=investigations`". `PUT`/`DELETE` evaluate the **stored**
case's attributes (the record being modified), not the incoming payload,
and so do `PUT`/`DELETE /fhir/Task/{id}`. All four read that case with its
row locked in the write's own transaction, so a status or classification
changed just before the write is the one decided on. A caller may therefore
move a case it may write into a status or type it may not.
No schema change — these are the case's existing fields; a dedicated
per-case **sensitivity tier** column remains an optional roadmap add.

The same pass supplies **environment attributes** (verifier 0.5
`Policy::evaluate_with_context`, §10): `auth::request_env_attrs` derives
`env.hour` / `env.after_hours` (UTC) at the service edge so a deployment
can add e.g. "deny write when `env.after_hours=true` unless
`access=admin`". Value templates (`$sub` / `$email`) additionally let a
rule express **ownership** (`resource.owner: ["$sub"]`) once a record
carries an owner attribute.

**Mask-on-allow (obligations, verifier 0.6, §11).** An allow rule may
attach `"obligations": ["mask"]`; `authorize_record` returns the
decision's obligations and `GET /api/cases/{pid}` honours `mask` by
returning a **redacted** case (`mask_case` drops `subjects` /
`identifiers` / `same_as` / case number, keeps the descriptive shell) —
so a policy can grant a *masked* read (e.g. cross-department) without a
separate endpoint. A `mask:<group>` or malformed `mask:` obligation masks
in full too, since this service has no field groups. This makes ABAC the driver for the case service's
per-record masking (previously a deferred item).

**A masked caller may not replace a case.** It cannot send back what it was
not shown, so a `PUT` built from the masked view would put the redacted
values over the real ones. `PUT /api/cases/{pid}`, `PUT /fhir/Task/{id}` and
an import row that would replace a stored case are refused where any mask
obligation applies to the caller on that case, on the `write` decision or on
the `read` decision (`auth::authorize_replace`): `403`, over FHIR an
`OperationOutcome` with code `forbidden`, and in an import an error row with
code `forbidden`. It is decided on the stored case, on the locked row, with
the `write` decision above, and is a no-op while enforcement is off.
Deletes, links and merges do not take it.

**Cross-service link authorisation (governance).** The `subject_of` /
`about` edge (§8.6) is **sensitive data**: the edge itself asserts a
person is the subject of a government case. Per
[cross-service linking §10](../../../agents/share/cross-service-linking.md),
both **creating** and **reading** such an edge require at least the
authorisation needed to **read the case** — the link endpoints
(`POST`/`GET`/`DELETE /api/cases/{pid}/links`) are never more
permissive than `GET /api/cases/{pid}`. An unauthorised caller must not
even learn that the edge exists (responses do not distinguish "no such
edge" from "not authorised"). This authorisation requirement also
constrains the aggregator: its `single-view` / `neighbors` responses
MUST honour the same authz/masking before surfacing a case→person edge
(see §12). See [§12](#12-compliance) for the audit + masking obligations.

**Bulk import/export endpoints (§8.7, BLK-5).** `POST`/`GET
/api/cases/import[/{id}]`, `POST`/`GET /api/cases/export[/{id}]`, `GET
/api/cases/bulk-jobs` (who sees which job: §8.7) — mounted as a separate route table
(`bulk::handlers::routes()`) alongside `controllers::cases::routes()`.
`POST /import` falls under the same `DESTRUCTIVE_POST_SUFFIXES` /import
entry named above; the privileged export paths (`masking_profile=full`
or `include_soft_deleted=true`) are checked explicitly in the handler
against `Action::Destructive`, not via the coarse method-derived action.

**FHIR R5 endpoints (§13, family contract [`agents/share/fhir.md`](../../../agents/share/fhir.md)).**
`GET /fhir/metadata`, and read/create/update/delete/search at
`/fhir/Task{,/{id}}` (`controllers::fhir::routes()`) — a best-effort
mapping of the stored `Case` to a FHIR `Task` (§13 lists the documented
lossy fields). Sits behind the same blanket auth+ABAC guard as `/api/*`
(not on the public allow-list except `/fhir/metadata`'s discovery role).
Subject-reference masking on the `for`/`focus` element is a documented
open gap (§13), since the crate has no dedicated field-masking module —
`mask_case` lives beside the native controller instead.

**Compliance endpoints (§12.0/§12.0.1).** `GET /api/cases/audit/verify`,
`GET /api/cases/records/verify`, `GET /api/cases/checkpoint`,
`POST /api/cases/checkpoint/verify`, `POST /api/cases/{pid}/erase`,
`GET /api/cases/{pid}/audit/disclosures` (all under the `cases`
controller, alongside the data they verify), plus the service-level
`GET /api/compliance` and `GET /api/compliance/sbom`
(`controllers::compliance::routes()`). `POST /{pid}/erase` is a
declared destructive action (`access=admin`); the rest are reads,
gated only by the coarse blanket guard when it is on.

## 10. Persistence

PostgreSQL via **sqlx**, with no ORM (since 2026-11-08, §13 CASE-SQLX;
[`spec/tech-stack/index.md`](../../../spec/tech-stack/index.md) §5).
**Every statement the service runs is in `src/models/`**, one module
per table, as a `sqlx::query!` / `query_as!` / `query_scalar!` literal
compile-checked against the committed `.sqlx/` (`SQLX_OFFLINE=true` in
CI and the image; `scripts/ci-check.sh test-db` runs `cargo sqlx
prepare --check` against the migrated schema). There is no dynamic
SQL: no `QueryBuilder`, `raw_sql` or `AssertSqlSafe`, so this crate has
no `ci/sql-allowlist.txt` entry. Optional filters are static, as
`($1::text IS NULL OR status = $1)` (review queue) and
`($1::timestamptz IS NULL OR created_at >= $1)` (the `links?since=`
reconciliation pull). `ctx.db` is axa's `sqlx::PgPool` (axa's `sqlx`
feature). A helper that writes takes an `axa::sqlx::Db` (the pool, or
the caller's open transaction), which is how a `cases` row, its
`event_outbox` row and its chained `audit_logs` row commit in one
transaction under the `outbox` transport. The chain append's
`pg_advisory_xact_lock`, head read and insert run on one connection.

The schema is the plain SQL under `migrations/`, seventeen reversible
`<version>_<name>.up.sql` / `.down.sql` pairs (`2022010100000001_cases`,
`…02_audit_logs`, `…03_merge_records`, `…04_event_outbox`,
`…05_entity_links`, `2026072600000006_compliance`,
`2026072700000007_case_content_hash`, `…08_blake3_digests`,
`…09_sha3_digests`, `…10_drop_blake3`, `…11_integrity_mac`,
`2026080300000012_review_queue`, `…13_bulk_jobs`,
`2026110900000014_review_queue_evidence`,
`2026120500000001_name_candidate_index`, `…02_search_change_xid`,
`2026122400000001_bulk_jobs_key_per_actor`), embedded by
`sqlx::migrate!` and recorded in `_sqlx_migrations`. `db migrate | down
[steps] | reset | status` run through `axa::sqlx`; `auto_migrate` is on
in development. The BLAKE3 columns are added and then dropped, so the
sequence replays the schema's history in order.

The `entity_links` table is **separate** from the within-entity `Case`
payload (the partition rule, §5) and is the **outbound** edges only — the
inverse is the far endpoint's concern and the aggregator stores both
directions. Schema per
[cross-service linking §4.1](../../../agents/share/cross-service-linking.md):

```sql
CREATE TABLE entity_links (
    id           UUID PRIMARY KEY,
    from_pid     UUID NOT NULL,          -- local case (FK to cases)
    kind         TEXT NOT NULL,          -- subject_of | about
    to_ref       TEXT NOT NULL,          -- EntityRef URN of the far record (e.g. person:0c4f…)
    role         TEXT,
    confidence   DOUBLE PRECISION,       -- 1.0 operator-asserted; <1 suggested
    provenance   TEXT NOT NULL,          -- operator | import | matcher_suggested
    valid_from   DATE,                   -- subject-of start (nullable)
    valid_to     DATE,                   -- subject-of end (nullable)
    created_at   TIMESTAMPTZ NOT NULL,
    deleted_at   TIMESTAMPTZ,            -- soft-delete (withdrawn edge)
    UNIQUE (from_pid, kind, to_ref, valid_from)   -- idempotent upsert key
);
```

This table is never read by the matcher (the partition rule, §5).

**Bulk import/export tables (§8.7, BLK-5).** `2026080300000012_review_queue`
( `id`, `record_id_a`/`record_id_b` UUID pair normalized and
UNIQUE, `match_score`, `match_quality`, `detection_method`,
`score_breakdown` JSONB, `status` default `pending`, `provenance`
default `operator`, `reviewed_by`, `created_at`, `reviewed_at`) and
`2026080300000013_bulk_jobs` (`id`,
`kind`, `entity`, `format`, `status`, `params` JSONB, the `rows_*`
counters, `actor`, `idempotency_key` with a unique index on `(entity,
kind, actor, idempotency_key)`, `input_url`/`result_url`/`error_report_url`,
`created_at`/`updated_at`/`expires_at`). Neither table is read by the
matcher or by `entity_links`; `review_queue` rows reference `cases.pid`
values but carry no foreign key (mirroring the family's other
review-queue tables), since a queued pair can outlive either side being
merged or soft-deleted.

**Match evidence on review-queue rows.** `2026110900000014_review_queue_evidence`
adds a nullable `evidence` JSONB column: the matcher's `Evidence` for
the pair, written on insert and refreshed on every re-scan upsert, like
the score columns. Rows queued before it stay `NULL`, and a reader
treats `NULL` as "not recorded", never as "no evidence". The `.down.sql`
drops the column.

## 11. Testing strategy

DB-free tests: `tests/matching.rs` (matcher embedding + JSON
round-trip), the `src/validation.rs` unit tests (title, `opened_date`
formats, blank identifier / subject / keyword), the `src/auth.rs` unit
tests (mint a real PASETO v4 public token + matching Ed25519 key
in-process, then assert
valid → claims and missing / non-bearer / expired / tampered /
empty-verifier → `401`; plus the blanket-enforcement decision —
`parse_bool` truthy/falsey cases and `enforce` off-no-token → `Ok`,
on-public → `Ok` (incl. `/metrics.prom`),
on-protected-no-token / expired / tampered → `401`,
on-protected-valid → `Ok`), the `src/merge.rs` unit tests (former-title
alias, scalar fallback, list union, transferred snapshot), the
`escape_like` unit test (search wildcard neutralisation), the
`src/openapi.rs` unit tests (well-formed doc; core + merge + whoami +
search + metrics endpoints), the `src/metrics.rs` unit tests (`render`
yields valid Prometheus text + the content-type constant), the
`src/streaming.rs` unit test (publish/read-back),
and controller validation unit tests (blank-title and malformed-date →
`422` pins; the `check-duplicates` ranking — `score_desc` ordering
incl. NaN, and a DB-free reproduction of the in-memory scan that pins a
deterministic docket twin scoring `1.0` ahead of an unrelated case).
Request-level tests (`tests/requests/cases.rs`, axa testing
harness) cover the CRUD + match endpoints, the audit/event trail
(including the merge's two audit actions — `merged` on the survivor and
`merged_into` on the duplicate — and the duplicate's `deleted` event),
`whoami` (no token → `401`), blanket enforcement (with
`CASE_REQUIRE_AUTH=1` set in-test: un-authed `GET /api/cases` → `401`,
public `GET /api-docs/openapi.json` → `200`; `#[serial]`), and
OpenAPI/Swagger but require Postgres, so they are `#[ignore]`-gated —
run with `cargo test -- --ignored` and a `DB_URL`.

## 12. Compliance

Cases can hold government and personal data; honour the family
compliance posture (HIPAA/NHS/GDPR) for any audit and access controls
added later. Subjects are stored as opaque identifiers, not embedded PII.

### 12.0 Tamper-evident audit history and read/disclosure auditing

Adopted 2026-07-25 from the family reference implementation in the
care-pathway service, per
[`spec/compliance` §8.5](../../../spec/compliance/index.md) step 3 — the
personal-data services take the audit chain first, because **case data is
personal data** and a case record is *about* someone.

- **Hash chain** ([`src/compliance/audit_chain.rs`](../src/compliance/audit_chain.rs)).
  Migration `m20260726_000006_compliance` adds `prev_hash` / `hash` /
  `context` / `disclosure` / `redacted_at` to `audit_logs`. Each row binds
  its own content **and its predecessor's hash**, so inserting, deleting,
  reordering or editing a row breaks verification there and after
  (HIPAA §164.312(c)). `GET /api/cases/audit/verify` reports the counts,
  every break with its row id and kind, and the chain head. Appends take
  `pg_advisory_xact_lock`; under `CASE_EVENT_TRANSPORT=outbox` they are
  fully serialised, and under `memory` a concurrent-append fork is
  possible and is reported rather than hidden.
- **Read/disclosure auditing** ([`src/compliance/disclosure.rs`](../src/compliance/disclosure.rs)).
  `CASE_AUDIT_READS` (**default off**) audits `get` / `list` / `search`.
  The caller declares context in `X-Purpose-Of-Use` and
  `X-Disclosure-Recipient` (normalised against a closed vocabulary, never
  echoed). On `GET /api/cases/{pid}` the audit row is written **after**
  the record-level authorization decision, so a denied request — which
  disclosed nothing — never enters the accounting. Collection reads are
  recorded against the nil `pid` so they cannot corrupt any single case's
  accounting.
- **Accounting of disclosures** (§164.528).
  `GET /api/cases/{pid}/audit/disclosures` is gated behind the **same
  record-level authorization as reading the case**: learning who a case
  was disclosed to reveals that the case exists, so the accounting cannot
  be more open than the record it describes (linking doc §10). It states
  whether it is complete or `INCOMPLETE` because read-auditing is off.
- **Fail-open vs fail-closed.** `CASE_AUDIT_FAIL_CLOSED` (**default
  off**) decides what happens when an audit write fails: off logs and
  serves the read; on refuses it with `503`, disclosing nothing the
  service cannot account for. A deployment holding real case data should
  set it, along with `CASE_AUDIT_READS` and `CASE_REQUIRE_AUTH`.

### 12.0.1 Row-level integrity, GDPR Art. 17 erasure, external-witness
checkpoints, and the SBOM/identification surface

Landed 2026-07-26/27, the same rollout round as §12.0 (ported from the
care-pathway reference, then propagated to person and worker). All four
close gaps §12.0's original text left open; they are documented here
rather than duplicated per module — see each module's own doc comment
for the full rationale.

- **Row-level record integrity** ([`src/compliance/record_integrity.rs`](../src/compliance/record_integrity.rs),
  migration `m20260727_000007_case_content_hash`). Every `cases` row
  carries a `content_hash` (SHA-256 over its own content and lifecycle
  state), recomputed on every write. This is the audit chain's
  complement, not a duplicate: the chain proves the *trail* was not
  rewritten; this proves the *record* was not edited out of band (an
  attacker with SQL access who edits a stored case and writes no audit
  row defeats the chain but is caught here). `GET /api/cases/records/verify?limit=`
  (capped at 10 000) recomputes and reports `intact` / `unhashed` (rows
  predating the column — neither verified nor a mismatch) / `mismatched`.
  Row deletion leaves no trace here (see checkpoints, below).
- **GDPR Art. 17 erasure** ([`src/compliance/erasure.rs`](../src/compliance/erasure.rs)).
  `POST /api/cases/{pid}/erase` — a **destructive**, `access=admin`-gated
  action (`auth::DESTRUCTIVE_POST_SUFFIXES`), distinct from the soft
  `DELETE /{pid}` (which keeps the data). Erasure replaces the payload
  with a tombstone, soft-deletes the record, withdraws its `subject_of`
  cross-service links (§8.6) — leaving the accusation standing while
  erasing the detail would defeat the point — sets `transferred` and the
  free-text `reason` to `NULL` on every `merge_records` row naming the case
  as survivor or duplicate, clears the event outbox (below), destroys the `snapshot` of
  every audit row about the case while leaving `hash`/`prev_hash` intact
  (so the chain keeps verifying across the redaction), and appends a
  final chained `erased` accountability row. Irreversible and idempotent.
  **Outbox and events.** The case's sent `event_outbox` rows are deleted;
  in the unsent ones the label becomes `(erased)` and an edge's `role`
  `null`, and the rest stays, so the event still ships. The erasure then
  enqueues its own `unlinked` / `deleted` events (§8.6), labelled
  `(erased)`, on the same transaction; they add no audit rows. After the
  commit the in-process recent-events buffer is blanked the same way, and
  under the `memory` transport the events are published there.
  **Merged cases are not erased with it.** `also_held_by` in the answer
  lists every other case that merges connect to this one, in either
  direction and through any number of merges, and that is not itself
  erased. Each may still hold the content, so **the caller MUST erase each
  of them for the subject's erasure to be complete**. The `erased` row
  records their number (`also_held_by`) and `outbox_rows_cleared`.
  **Not reached:** events already sent to the bus; bulk import and export
  files, and an export's stored filter text; under `memory`, another
  replica's recent-events buffer, until it rolls over or restarts; and
  merges made before 2026-12-24 whose history row failed to write, which
  `also_held_by` cannot see.
  A case that is already soft-deleted or merged away still holds its
  payload, so it is erased in full the same way (a right does not lapse
  because the record was already retired), after the same record-level
  decision; `payload_erased` is `false` only when no such case was ever
  stored. A failed lookup is an error, never an empty erasure. **All of it is one
  transaction** (§13 CS-G1): a failure at any step leaves the case, its
  links and its audit trail exactly as they were. The `erased` row is the
  last statement inside that transaction, after the chain's advisory lock
  is taken on the same connection (just before the redaction sweep, and
  after the case, link and outbox rows are updated, the order every other writer
  takes them in), so it commits only with the erasure it records and a
  rollback leaves the chain head where it was.
- **External-witness checkpoints** ([`src/compliance/checkpoint.rs`](../src/compliance/checkpoint.rs)).
  The hash chain cannot detect **tail** deletion (delete the last *N* rows
  and there is no successor left to break). `GET /api/cases/checkpoint`
  takes a signed statement of the chain's current head/position/depth
  (also emitted as an `INFO` log line, `target: "audit_checkpoint"`, so a
  deployment shipping logs off-host has a witness for free) — it must be
  **stored outside this service's database** to be worth anything.
  `POST /api/cases/checkpoint/verify` checks a previously-taken checkpoint
  against the current chain and reports whether it is still honoured.
  `204` when the chain is empty.
- **Keyed integrity MAC** ([`src/compliance/mac.rs`](../src/compliance/mac.rs),
  embedding the shared [`integrity-mac`](../../../integrity/integrity-mac-rust-crate)
  crate; migration `m20260727_000011_integrity_mac`, superseding an
  interim BLAKE3 digest added and dropped the same day —
  `m20260727_000008`/`_000010`). An HMAC-SHA256 tag over the audit-chain
  and record-integrity pre-images, keyed by `CASE_INTEGRITY_MAC_KEY` /
  `_KEY_FILE` / `_KEY_ID` / `_KEYS_RETIRED`, HKDF-subkeyed per
  (service, domain) so a tag cannot transfer between purposes or
  services. **Default off**: no key configured ⇒ no MAC written, and
  existing rows report *unverifiable* rather than *mismatched* — the
  control an attacker with database access but not the key cannot forge,
  distinct from what a hash alone defends against.
- **SBOM / build-provenance / service-identification** ([`src/compliance/soup.rs`](../src/compliance/soup.rs),
  [`src/compliance/mod.rs`](../src/compliance/mod.rs) `Build`,
  [`controllers/compliance.rs`](../src/controllers/compliance.rs)).
  `GET /api/compliance` reports version, source commit, `SOURCE_DATE_EPOCH`
  presence, and whether the running binary qualifies as a reproducible
  release, plus an explicit `not_claimed` list (this is a governmental
  case registry, not IEC 62304 health software; not an FD&C §524B cyber
  device). `GET /api/compliance/sbom` serves a CycloneDX 1.5 SBOM + the
  SOUP register (`compliance/soup.tsv`), derived from `Cargo.lock` at
  compile time so it cannot drift from the running binary. Both sit
  behind the same blanket guard as `/api/*` (deliberately not public —
  the SBOM names exact dependency versions, which is exactly what an
  attacker needs to match a deployment against published advisories).

**Still not adopted**: the GDPR residency / lawful-basis / Art. 9
declarations (`disclosure.rs` explicitly does not record `residency` /
`lawful_basis` / `art9_condition` / `transfer_safeguard` — see its own
tests), and the FHIR **ONC/HTI conformance machinery** specifically —
US Core profile validation, terminology/value-set binding, `$validate`,
SMART discovery, and Bulk Data `$export`
([`agents/share/fhir.md`](../../../agents/share/fhir.md) §2.3 /
[`compliance-for-healthcare.md`](../../../agents/share/compliance-for-healthcare.md)
§2.3). This is narrower than "no FHIR" — the base FHIR R5 `Task` CRUD +
search surface is landed (§13, §9) — it is the certification-grade
conformance layer on top that remains open. `compliance/lifecycle.md`
and `compliance/traceability.tsv` (which care-pathway, the reference,
already carries) are also not yet ported here.

### 12.1 Cross-service `case ↔ person` link governance

The `subject_of` / `about` edge (§8.6) is the **highest-governance** v1
cross-service kind
([cross-service linking §10](../../../agents/share/cross-service-linking.md)),
because the edge *itself* is sensitive data: it asserts a named person is
the subject of a government case. It therefore carries the case service's
full compliance posture, not the lighter affiliation posture of the other
edge kinds. The implementation MUST enforce:

- **Access control on create AND read.** Both writing and reading a
  `subject_of` edge require at least the authorisation needed to read the
  case (§9). The link endpoints are never more permissive than
  `GET /api/cases/{pid}`. An unauthorised caller MUST NOT learn the edge
  exists — a denied read is indistinguishable from "no such edge". **A
  record-level deny on the single-case link endpoints
  (`/api/cases/{pid}/links*`) is reported as `404`, never `403`** (T-9,
  §13, matching care-pathway's `continues_as` precedent,
  [cross-service-linking §10.2](../../../agents/share/cross-service-linking.md)):
  a `403` there would itself disclose that this case carries a
  `subject_of` edge. This fold is deliberately **narrower than the case
  record itself** — `GET /api/cases/{pid}` keeps returning `403` on a
  denial, since a case is not disclosed merely by existing, and the
  *bulk* reconciliation pull (`GET /api/cases/links`) also stays `403`,
  since it is not scoped to any one case's existence. An unauthenticated
  `401` is left alone everywhere: "you sent no credential" discloses
  nothing, and folding it into `404` would leave the caller retrying a
  URL it should be authenticating to instead.
- **Audit every read and write of these edges.** Each `POST`/`GET`/
  `DELETE` on `/api/cases/{pid}/links` — and any `single-view` that
  surfaces such an edge — writes an `audit_logs` row, consistent with the
  case service's existing CRUD audit trail (§6.9), with the `actor`
  stamped from the verified token.
- **Privacy masking.** The edge is sensitive data subject to masking. The
  aggregator's `single-view` / `neighbors` responses MUST honour the same
  masking and authorisation as the case service before surfacing a
  case→person edge; the edge is suppressed entirely for unauthorised
  callers rather than masked-but-present.

These obligations are why `case ↔ person` is governed more strictly than
the other v1 edge kinds even though it shares the same edge shape.

## 13. Tasks (live work queue)

- [x] **2026-12-24 — A masked caller may not replace a case (repo
      `tasks.md` UPD-2).** A caller who could write a case but read it only
      masked could `PUT` the masked view back, over REST, FHIR or a bulk
      import, and wipe `subjects`, `identifiers`, `same_as` and
      `case_number`. It is now refused (§9). Tests:
      `tests/export_masking.rs` and `tests/bulk_record_level.rs`
      `an_import_may_not_replace_a_case_masked_for_the_submitter`; each
      failed before.
- [x] **2026-12-24 — Bulk import and export take the submitter's
      record-level decisions (repo `tasks.md` UPD-2).** An import could
      replace a case its submitter may not write, and an export held every
      case it selected, unmasked under `full` (§8.7). The job now keeps the
      submitter's verified claims, which settles the open question this
      section and §16 carried: the claims are not synthesised, and only the
      submit handlers write them. Also fixed: one unreadable payload shifted
      the `pid` of every later export row onto another case. Tests:
      `tests/bulk_record_level.rs`; each failed before.
- [x] **2026-12-24 — Merge and delete races, and copies an erasure left
      (repo `tasks.md` UPD-3, UPD-4).** A merge folded payloads read before
      it locked the rows, so an edit committed in between was lost, and its
      history row was written after the commit, best-effort. Both are now on
      the merge's transaction (§6.8). A delete that lost a race was reported
      twice, and an edge could be added to a case being erased; both are now
      `404`. An erasure left the title in the event outbox and the
      recent-events buffer, a free-text `role` on the edges and `reason` on
      the merges, told the link-graph nothing, and did not say which merged
      cases still held the content (§12.0.1, §8.6). Tests:
      `tests/erasure_outbox.rs`, `tests/merge_event.rs`, and in
      `tests/requests/cases.rs`
      `a_merge_keeps_an_edit_committed_while_it_waited`,
      `a_merge_whose_history_cannot_be_written_changes_nothing`,
      `a_delete_or_link_racing_a_delete_is_404_and_writes_nothing`,
      `erasure_names_the_cases_that_still_hold_the_content` and
      `erasure_blanks_the_recent_events_and_reports_itself`.

- [x] **2026-12-24 — The events feed and the write decision.**
      `events/recent` gave every caller the titles of all cases; it now
      follows the caller's record-level read (§6.9). `PUT` and `DELETE`, over
      REST and FHIR, decided on a row read before the write locked it, so a
      case closed in between could still be written; the decision is now on
      the locked row (§9). Tests: `tests/masking.rs`,
      `tests/export_masking.rs` and `tests/fhir_write_abac.rs`; each failed
      before.

- [x] **2026-12-24 — Erasure, update, merge and masking defects.**
      Erasure looked up only live rows, so a soft-deleted or merged-away
      case kept its title and payload while the answer said it was
      handled, any lookup error counted as "no live case", and
      `merge_records.transferred` kept the payload in every case; all
      three are fixed (§12.0.1). The self-merge guard compared ids as
      text, so one UUID in two spellings merged a case into itself. An
      update racing a delete or erasure wrote onto the retired row; it is
      now a `404`, over FHIR too. Any `mask` obligation, grouped or
      malformed, now masks. The audit and merge-history reads no longer
      show payload snapshots to a masked caller (§6.9). Tests:
      `erasing_a_deleted_case_destroys_its_payload`,
      `erasing_either_side_of_a_merge_clears_its_snapshot`,
      `an_erasure_whose_lookup_fails_is_an_error`,
      `merge_with_one_pid_spelled_two_ways_is_422`,
      `an_update_racing_a_delete_is_404_and_writes_nothing` and
      `tests/export_masking.rs`; each failed before.

- [x] **2026-11-20 — SEC-G10: FHIR writes take the record-level decision and validation.**
      `PUT` and `DELETE /fhir/Task/{id}` loaded the case but skipped the
      `authorize_record` check `PUT` / `DELETE /api/cases/{pid}` run on the
      stored case, so a `resource.*` policy (e.g. no writes to a closed
      case) was bypassed through FHIR; and FHIR create and update skipped
      `validation::problems`, including the SEC-M1 input-size caps. Both
      now match the native surface: a refusal is a FHIR `OperationOutcome`
      (`403` / `401`), and validation failures are a `422` `processing`
      outcome with one issue per problem. `tests/fhir_write_abac.rs` fails
      without the fix (a closed case was rewritten with `200`). Repo
      `tasks.md` SEC-G10.

- [x] **CS-FH1 (S, security) — Masked readers cannot search on hidden values.**
  *(Done 2026-11-10; found by the survey after organization ORG-T6.)*
  A caller who may read a case only masked could still learn a value
  the masked view hides from whether a search returned the case. FHIR
  `GET /fhir/Task?identifier=` matched the real record and then rendered
  it masked, and REST exact search (`GET /api/cases/search`) reads the
  identifiers and subjects fields, which `mask_case` removes. FHIR
  search now matches its parameters against the masked form for such a
  caller. REST exact search keeps a masked caller's hit only when every
  query token occurs in a field the masked view keeps (title, alternate
  titles, agency name, keywords: `SearchEngine::masked_view_matches`);
  requiring every token closes a `+title +hidden` conjunction, at the
  cost that a masked caller's looser query can miss a case it could
  read. Fuzzy and phonetic search already read only kept fields. No
  change with `CASE_REQUIRE_AUTH` off or for a caller with no `mask`
  obligation. Tests: `search::tests::masked_view_matches_only_the_kept_fields`
  and `tests/masked_search.rs` (its own binary), which fails at the
  REST assertion with the REST check removed and at the FHIR assertion
  with the FHIR change removed.
- [x] **CS-RQ1 (S) — Page the review queue.** *(Done 2026-11-10.)*
  `GET /api/cases/review-queue` returned at most 500 rows with no
  cursor, so a longer queue could not be read past its first page, and
  a larger `limit` was quietly clamped where `agents/share/restful.md`
  §Pagination refuses it (found by place T-20). It now pages through
  `axa::cursor_pagination` like `GET /api/cases`: `?limit=&cursor=`,
  default 100, at most 500, a `422` above that or on an unsigned cursor,
  `Link: rel="next"` while more follow; whether more follow is decided
  before any record id is concealed. `tests/requests/review_queue_paging.rs`
  seeds 520 pairs and walks them to the end, each seen once.
- [x] **CS-M1 (S) — merge locks both rows under both transports.**
  *(Done 2026-11-08; repo `tasks.md` CS-M1, the same fix as
  care-pathway's CP-M1.)* `streaming::merge_and_emit` took its SEC-B5
  `FOR UPDATE` lock only under the `outbox` transport and re-checked only
  the duplicate, so under the default `memory` transport two concurrent
  merges could interleave and fold a retired duplicate into a survivor.
  It now opens one transaction under both transports, locks survivor and
  duplicate `FOR UPDATE` in pid order, re-checks both are active, and
  fails closed with `EntityNotFound` (`404`) writing nothing if either is
  gone. Under `memory` the in-memory events and best-effort audit rows
  follow the commit. `tests/requests/cases.rs`
  `merge_refuses_a_duplicate_retired_after_it_was_read` and
  `merge_waits_for_a_concurrent_lock_then_fails_closed` (a second
  connection holds the duplicate's lock until `pg_stat_activity` shows
  the merge blocked) both failed before.

- [x] **CS-E1 (S) — erasure removes the case from the search index.**
  *(Done 2026-11-08; repo `tasks.md` CS-E1.)* The erase handler calls
  `streaming::deindex_best_effort` after the commit, as soft delete does;
  `tests/requests/cases.rs` `erasure_removes_the_case_from_the_search_index`
  searches the index before and after, and failed before.

- [x] **CS-G1 — GDPR erasure is one transaction.** *(Done 2026-11-08;
  repo `tasks.md` "Found 2026-11-08 (moving case to sqlx)", the same
  defect as authentication's AU-G1.)* `POST /api/cases/{pid}/erase` ran
  its tombstone `UPDATE`, link sweep, audit redaction and `erased` append
  on one pooled connection with no transaction, so a failure part-way
  left a subject half erased: tombstoned with nothing in the audit trail
  saying why, or with the `subject_of` edge withdrawn and the audit
  content still held. The controller now opens one transaction for every
  step and commits once; each statement's effect is unchanged. The
  `erased` row stays **inside** it, unlike authentication's unchained
  `account_erased` row, which is written after the commit: it is a link
  in the hash chain and the controller's Art. 17(3)(b) accountability
  record, so it must commit with the erasure and must not exist without
  it. The chain's `pg_advisory_xact_lock` is taken on the transaction
  (new `AuditModel::lock_chain`) before the redaction sweep and held to
  the commit, so no other audit row about the case can land between the
  sweep and the `erased` row and survive unredacted, and the head the
  row chains onto cannot move. It is taken after the case and link rows
  are updated, matching every other writer's order (entity row, then
  chain lock), so an erasure cannot deadlock a concurrent mutation. On a
  rollback no row is appended and the head is unchanged, so the chain
  verifies on both paths. `tests/requests/cases.rs`
  `erasure_failing_late_leaves_nothing_changed` makes the last step fail
  with a trigger on `erased` inserts and checks the case is live and
  unchanged, its link still active, nothing redacted, no `erased` row
  and the chain verifying; then that a retry erases fully. It failed
  before (the case was already tombstoned).
- [x] **CS-T1 — `db truncate` clears every service table.** *(Done
  2026-11-08.)* `models::delete_all_rows` left `event_outbox`,
  `bulk_jobs` and `review_queue`, so a truncated database still held
  unsent events the relay would ship, bulk jobs, and review pairs for
  records it no longer had. They are now deleted first; no table
  declares a foreign key, so the order is safe either way. axa's own
  `axa_queue` is left to axa. `truncate_clears_outbox_bulk_jobs_and_review_queue`
  seeds a row in each, truncates, and checks all seven tables are empty;
  it failed before.
- [x] **SEC-B3 — concurrent bulk imports of one stable key make one
      row.** *(Done 2026-11-08.)* The bulk import's per-row upsert was
  a plain find-then-write, so two importers of one stable key could
  both miss and both insert. `bulk::pipeline::import_upsert` now takes
  `pg_advisory_xact_lock(hashtext('case' || ':' || key))` on its own
  transaction before the lookup and writes through the new
  `streaming::create_on` / `update_on` on that transaction, with the
  outbox and audit rows on it under `outbox`; `create_and_emit` /
  `update_and_emit` are those two on a transaction of their own, so
  the bulk and interactive paths share one write path (§8.7
  "Concurrency"). `stable_key_lock_tests::
  two_upserts_of_one_stable_key_give_one_row` holds the first upsert's
  transaction open, waits until Postgres reports the second blocked on
  the advisory lock, commits, and checks one row and an in-place update;
  with the lock call removed it fails with two rows. DB-gated suite
  69 → 70, unit tests 272.

- [x] **CASE-SQLX — SeaORM → sqlx.** *(Done 2026-11-08;
  [`spec/tech-stack/index.md`](../../../spec/tech-stack/index.md) §5,
  following organization's ORG-SQLX and authentication's move.)*
  Replaced SeaORM with direct sqlx so a reviewer can read every
  statement the service runs (§10). `src/models/` is the one SQL area:
  the `_entities/` SeaORM entities became plain row structs, and the SQL
  that lived elsewhere (the merge's SEC-B5 `FOR UPDATE` lock and liveness
  re-check in `streaming.rs`, the erasure's tombstone write and link
  sweep in `compliance/erasure.rs`, the checkpoint anchor and row counts
  in `compliance/checkpoint.rs`, the relay's retention purge, the
  lost-job `UPDATE` in `bulk/reconcile.rs`, the MAC re-sign walks in
  `tasks/integrity_resign.rs`, the reindex and seed counts, and
  `App::truncate`) moved into it. 63 `query!` / `query_as!` /
  `query_scalar!` literals in `src/models/`, plus 11 that only tests run
  (the lost-job DB tests and four integration tests), all
  compile-checked against the committed `.sqlx/`; no `QueryBuilder`,
  `raw_sql` or `AssertSqlSafe`, so no `ci/sql-allowlist.txt` entry.
  `axa`'s `sea-orm` feature is now `sqlx`; `sea-orm`,
  `sea-orm-migration` and the `migration/` crate are gone (386 → 349
  unique normal dependencies). The thirteen migrations, SeaORM
  schema-builder Rust with some `execute_unprepared` SQL, were written
  out from a `pg_dump` of the old schema as plain SQL in sqlx's flat
  reversible layout, one per old migration in the same order, and proved
  identical: `pg_dump --schema-only` of a database migrated by the old
  code and one migrated by the new differ only in `seaql_migrations` vs
  `_sqlx_migrations`. `db migrate | down | reset | status` run through
  `axa::sqlx` and were each exercised against a real database.
  Compliance behaviour is statement for statement what it was: the audit
  chain still takes `pg_advisory_xact_lock`, reads both heads and
  appends with a writer-stamped, microsecond-truncated `created_at`;
  redaction still nulls `snapshot` and stamps `redacted_at` without
  touching `hash`/`prev_hash`; the record digests, MACs and checkpoints
  are computed exactly as before; the merge still locks both rows `FOR
  UPDATE` in pid order and fails closed on a retired duplicate; the
  relay still claims with `FOR UPDATE SKIP LOCKED` and acks in the same
  transaction; the `entity_links` upsert is still `ON CONFLICT … DO
  UPDATE` on the `NULLS NOT DISTINCT` key, reviving a withdrawn edge.
  A crate-local `models::ModelError` replaces axa's SeaORM-only one and
  converts into the same `axa::Error` answers. Timestamps stay
  `DateTime<FixedOffset>` and `entity_links` dates `NaiveDate`, so every
  serialized row is unchanged. **INT-V1:** the DB test
  `a_written_record_verifies` (create, update, merge survivor and
  duplicate all verify; a title edited in SQL is flagged) passes on the
  old code as on the new: case is **not affected**, as organization was
  not. Its pre-image binds no server-set column, the soft-delete and
  erasure stamps are truncated to microseconds before they are hashed,
  the payload has no numbers, and `serde_json`'s sorted map re-orders
  whatever key order JSONB returns. No test edited to pass: test edits
  only replace SeaORM queries and connections with model helpers or
  `query!` literals, keeping every assertion; the disclosure no-op test
  swaps SeaORM's mock connection for a lazy pool that cannot connect.
  DB-gated suite 65 → 66 (the INT-V1 test), unit tests 271, all passing.
  The SEC-B3 bulk-upsert lock is **not** added (§8.7; since closed,
  see SEC-B3 below).

- [x] **KC-1: optional Keycloak bearer acceptance; PASETO as a feature
      (2026-09-29).** `paseto` (default) and `keycloak` (off) cargo
      features; `CASE_KEYCLOAK_*` configuration; `request_claims` /
      `enforce_request` feed the blanket guard, the extractors and so the
      record-level `authorize_record` and link/bulk authz; `tests/keycloak_guard.rs`.
      Verifier side: `authentication-verifier` KC-1.

- [x] **T-7 (M) Batch `POST /api/cases/deduplicate` endpoint.**
  `src/auth.rs::DESTRUCTIVE_POST_SUFFIXES` already lists `/deduplicate`
  as a destructive-action path (matching `agents/share/match-search-merge.md`'s
  "Batch — `POST /api/<plural>/deduplicate` scans the entire index"),
  but no such handler is registered: `grep -n "fn deduplicate" src/`
  finds nothing and `controllers::cases::routes()` (spec §9, this
  file's own `AGENTS.md` API table) has no `/deduplicate` entry —
  *(verified: `grep -n "deduplicate" src/controllers/cases.rs src/app.rs`
  returns no route/handler; the const only appears in `src/auth.rs`)*.
  Add the batch-scan handler (search-blocked candidates, same pattern
  `check-duplicates` already uses) that enqueues pairs into
  `review_queue` at `provenance = "batch"` (T-8 below must land the
  queue's REST surface first, or expose the batch results directly).
  Three-part change: spec §9 + `src/controllers/cases.rs` + a DB-gated
  request test.
  **Acceptance:** `POST /api/cases/deduplicate` returns candidate pairs
  above threshold, writes them to `review_queue`, and a DB-gated test
  proves the round-trip; `DESTRUCTIVE_POST_SUFFIXES`'s existing 401/403
  matrix test now exercises a real route instead of a placeholder path.
  **Resolved.** Added `deduplicate` to `src/controllers/cases.rs`,
  registered at `POST /api/cases/deduplicate`. Reuses the
  historically-unused `CHECK_DUPLICATES_SCAN_CAP` (1000) as the number
  of active cases loaded as **scan seeds**, and for each seed asks the
  search index for its own blocked candidates (the same
  fuzzy-title/exact-identifier/phonetic routes and
  `CHECK_DUPLICATES_CANDIDATE_LIMIT` `check_duplicates` already uses),
  scoring each unordered pair at most once per request — a full O(n²)
  pairwise compare would have reintroduced exactly the scale cliff
  Tantivy blocking exists to remove (T-6). A candidate the index names
  outside the scan-seed page is fetched on demand (the same batch fetch
  `check_duplicates` uses), so a corpus larger than the cap still finds
  pairs where at least one side is a seed. Hits are persisted via the
  existing `review_queue::upsert` at `provenance = "operator"` (not
  `"batch"` as this task originally proposed — `"operator"` matches the
  vocabulary organization's own `/deduplicate` reference implementation
  uses, and this crate's `provenance` values are already
  `operator`/`import` per T-8's resolution; `"batch"` is not one of the
  cross-service-linking provenance tokens `agents/share/
  cross-service-linking.md` defines). **Acceptance met:**
  `tests/requests/cases.rs::deduplicate_finds_and_queues_a_stored_pair`
  (DB-gated) seeds a docket-matched near-duplicate pair plus an
  unrelated third case, calls the endpoint, and proves the full round
  trip: `duplicates_found`/`queued_for_review` are both 1, the reported
  pair matches the two real pids (not the unrelated one), the row is
  visible on `GET /review-queue` (T-8 composes with T-7), and a second
  scan upserts the same row rather than creating a duplicate. The
  existing `derive_action_matrix`/SEC-G6 unit tests in `src/auth.rs`
  already exercised `/api/cases/deduplicate` as a literal path; it is a
  real route now rather than a string with no handler behind it.
  Verified against a real Postgres
  (`scripts/test-db.sh up` + `scripts/ci-check.sh test-db`); `cargo test
  --lib` (264/264), `cargo clippy --all-targets -- -D warnings`, and
  `cargo fmt --check` all clean (crate + `migration/` subcrate both).

- [x] **T-8 (M) Expose the `review_queue` REST surface.**
  `src/models/review_queue.rs` already has `upsert`/`list`/`decide`
  functions (added for the bulk-import pipeline, BLK-5), and the
  `review_queue` table has carried `provenance` from day one, but
  nothing calls `list`/`decide` from a controller — *(verified:
  `grep -rn "review-queue\|review_queue" src/controllers/ src/app.rs`
  returns nothing)*. Every sibling entity that has a review queue
  (person / worker / place / thing / organization,
  `agents/share/match-search-merge.md` "Review queue") exposes
  `GET /api/<plural>/review-queue` and
  `POST /api/<plural>/review-queue/{id}/decision`; case has the table
  and the model helpers but not the endpoints, so a bulk-import row
  routed to review (§8.7) is currently invisible over the API. Add the
  two endpoints, first-writer-wins on `decide` per the family contract.
  Three-part change: spec §9/§13 + `src/controllers/cases.rs` (or a new
  `controllers/review_queue.rs`) + a DB-gated request test.
  **Resolution (2026-09-05):** ported organization-service's identical
  surface into `src/controllers/cases.rs` (kept in the same controller
  file rather than a new module, matching how case's other read-only
  collection endpoints — `/merges/recent`, `/audit/recent` — already
  live alongside CRUD): `ReviewStatus`/`ReviewQueueItem`/
  `review_row_to_item` (wire field names `case_id_a`/`case_id_b`, this
  entity's analog of organization's `organization_id_a`/`_b`),
  `GET /review-queue[?status=&limit=]` (unknown `status` token → `422`),
  and `POST /review-queue/{id}/decision` (first-writer-wins in SQL via
  the existing `decide` helper's `WHERE status = 'pending'` guard;
  `AlreadyDecided` → `422`, `NotFound` → `404`; each decision writes a
  best-effort `review_decision` audit row). Not added to
  `DESTRUCTIVE_POST_SUFFIXES` — organization's own review-decision
  endpoint isn't either; only `merge`/`deduplicate`/`import`/`erase` are
  destructive-tier. There is no `/deduplicate` (T-7) yet to create real
  rows through the API, so the DB-gated tests
  (`tests/requests/review_queue.rs`) seed a row directly through
  `crate::models::review_queue::upsert` — the same storage a bulk
  import or a future `/deduplicate` would both write through — then
  exercise both endpoints: a seeded `pending` item lists correctly and
  an unknown status filter is `422`
  (`review_queue_lists_a_seeded_pending_item`); a decision is
  first-writer-wins, a second decision on the same item is `422`, and a
  decision on an unknown id is `404`
  (`a_decision_is_first_writer_wins`). **Acceptance (adjusted):**
  `GET /api/cases/review-queue` lists pending pairs; `POST
  .../{id}/decision` accepts `confirmed`/`rejected` once and returns
  `422` (not `409` — matching the family's existing `decide` contract,
  e.g. organization's, rather than inventing a new status code for
  case alone) on a second decision of the same row; a DB-gated test
  proves both. Verified: `cargo build --lib`, `cargo clippy
  --all-targets -- -D warnings`, `cargo test --lib` (264 passed, 12
  ignored), `cargo test -- --ignored` against a real Postgres (36
  passed in the `mod.rs` binary, including both new tests), `cargo fmt
  --check`.

- [x] **T-10 (M) Carry match evidence through the service.**
  *(done 2026-11-09.)* Per
  [`agents/share/match-evidence.md`](../../../agents/share/match-evidence.md)
  §10 step 4: the matcher's `evidence` now rides on every match result —
  `check-duplicates` hits (`ScoredRef.evidence`), the `/match`
  `MatchResult`, `deduplicate`'s review items, the stored review queue
  (new `evidence` column, migration `2026110900000014`), and the bulk
  import's keyless-duplicate rows (`provenance = import`). The batch
  scan marks a pair `automerged` only on `score >= auto_merge_threshold`
  **and** `strength == proven` (§6.17); before this it never marked any
  pair, so the existing `deduplicate_finds_and_queues_a_stored_pair`
  test, whose pair shares a docket, now sees `automerged` / `proven`.
  Title value frequencies feed the evidence (§6.16, `src/frequencies.rs`,
  `MIN_FREQUENCY_POPULATION = 1 000`, lazy 10-minute cache, scan capped
  at 200 000). Evidence on a masked or concealed case is reduced to its
  aggregate, so it never discloses which identifier schemes a hidden
  case holds (§6.15). OpenAPI documents `Evidence`, `ScoredRef.evidence`,
  `/deduplicate` and `/review-queue`. Tests: unit
  (`auto_merge_needs_proven_evidence_not_just_score`,
  `redacted_evidence_discloses_no_scheme`,
  `rows_without_evidence_still_read`, the frequency floor and
  common-title tests, `spec_documents_match_evidence`) and DB
  (`deduplicate_leaves_a_title_only_pair_pending_as_consistent`,
  `deduplicate_leaves_a_contradicted_pair_pending`, the updated
  `deduplicate_finds_and_queues_a_stored_pair` and
  `can_check_duplicates_against_stored_cases`, evidence on the import
  path, and the masked `check-duplicates` assertions in
  `tests/export_masking.rs`).
- [x] **T-9 (S) `subject_of` link read denial should be `404`, not `403`,
  per the later family precedent.** *(resolved 2026-09-04.)* §12.1 of this spec already flags
  "a 'denied read is indistinguishable from no-such-edge' refinement
  remain\[s\] a follow-up" for the `case ↔ person` edge (landed
  2026-07-10, before the family settled the pattern). By 2026-08-24
  `agents/share/cross-service-linking.md` §10.2 established, for the
  *other* high-sensitivity edge kind (`continues_as`), that a denied
  read on a high-sensitivity link "is reported as `404`, not `403`" —
  a `403` itself discloses that the edge exists. `subject_of` is case's
  own high-sensitivity kind (§10.1) and case predates that precedent:
  *(verified: `src/controllers/links.rs::record_rejection` maps a
  policy denial to `403 forbidden`/`401 unauthorized` only — no `404`
  path exists for a record-level deny on `GET`/`POST`/`DELETE
  /api/cases/{pid}/links*`)*. Align case's link controller with the
  established pattern: a record-level deny on a links read returns
  `404` (an unauthenticated `401` stays as-is — it discloses nothing).
  Three-part change: spec §10.1/§12.1 update + `src/controllers/links.rs`
  + a DB-gated masking test alongside the existing `tests/masking.rs`.
  **Acceptance:** a caller whose policy denies `subject_of` link reads
  gets an identical `404` body for both "no such case" and "case exists,
  edge denied"; a DB-gated test pins both branches are indistinguishable,
  matching care-pathway's `continues_as` test shape.
  - **Resolved.** Split `src/controllers/links.rs::record_rejection`
    (now folds a `403` into `Error::NotFound` for the single-case
    `/api/cases/{pid}/links*` endpoints) from a new `bulk_rejection`
    (unchanged plain `403`/`401`, for the bulk reconciliation pull only
    — it is not scoped to one case's existence, so folding it would
    misstate rather than protect). DB-free unit tests pin both mappers
    plus the 401-is-not-folded case; a new DB-gated
    `tests/links_masking.rs` (its own test binary, mirroring
    `tests/masking.rs`'s process-wide-`OnceLock` reasoning) proves a
    denied caller gets `404` reading a case's links while an ordinary
    caller sees the link, and contrasts it against the case record
    endpoint staying `403` for the same denied caller.

- [x] **2026-09-02 — PRO-H12 slice 6: OpenTelemetry OTLP export.** This
  crate carried no `src/observability` module at all before this
  change. Added it as a port of care-pathway-service's slice 5 (repo
  `tasks.md` PRO-H12) — `src/observability.rs` (real OTLP/gRPC span +
  metric export, on by default at `OTLP_ENDPOINT`, disabled by setting
  it to the empty string), `App::init_logger`/`on_shutdown` wired in
  `src/app.rs`, and `observability::trace_mw` layered as the outermost
  middleware in `after_routes` — this crate's **only**
  router-construction surface, confirmed (not assumed) by grepping
  `src/`/`tests/` for a second `Router::new()`/`create_router`: the
  one hit is a unit test for the auth middleware, not an app-level
  router. No `otlp-test-tonic` rename was needed (this crate declares
  no `tonic` dependency of its own). See
  [`agents/share/rust-tracing-opentelemetry-stack.md`](../../../agents/share/rust-tracing-opentelemetry-stack.md)
  for the full rollout status. Like care-pathway, this crate carries
  its own IEC 62304 SOUP register (`compliance/soup.tsv`), so the port
  also required 9 new rows (5 main dependencies, 4 test-only — one
  more than care-pathway's, since this crate has no existing `reqwest`
  main dependency to reuse for the middleware test). Verified: `cargo
  fmt --check`, `cargo clippy --all-targets -D warnings`, `cargo deny
  check`, `cargo bench --no-run`, and the MSRV check (`cargo +1.96
  check --all-targets`) all clean; `cargo test --lib` 261/261 (was
  253, +8 new `src/observability.rs` unit tests); `cargo test --test
  otlp_export --test otlp_middleware` 4/4 (real protobuf crossing a
  real in-process gRPC socket).

- [x] **2026-08-21 — TSV bulk format + fuzzed row decoders.**
  `BulkFormat::Tsv` is accepted for import and export alongside `jsonl`
  and `csv`. TSV shares the CSV codec rather than forking it — the codec
  takes a `delimiter: u8` and `BulkFormat::delimiter()` is the one place
  that maps format → byte. The delimiter is declared by the caller, never
  inferred: reading CSV as TSV resolves no column and reconstructs the
  row from nothing (a per-row error here, since a required field is
  missing; a silently empty record for an entity whose fields were all
  optional), and a test pins that the data is not recovered either way.
  Tab-containing fields are quoted by the `csv` crate, so free text is
  safe. A new `bulk_decoders` fuzz target drives both delimiters and the
  JSONL path over arbitrary bytes, pinning never-panic, determinism, and
  the §7 per-row error contract.


- [x] **2026-08-21 — FUZZ-2: cargo-fuzz harness for the request-path
  logic.** Three coverage-guided targets over the pure, total code that
  faces the network: `validate_json` (bytes → `serde_json` → `Case` →
  `validation::problems`), `validate_built` (the validator driven from
  raw bytes, so the fuzzer controls array cardinality directly rather
  than having to learn JSON first), and `merge_cases` (the merge fold over
  two arbitrary payloads). Invariants pinned: never-panic; validation is
  deterministic and its **problem report is bounded** independent of
  payload size (the generalisation of SEC-M8, which the unit tests pin
  only for one hand-written payload); merge keeps the survivor's
  `title` and is **absorbing**, so a retried merge cannot inflate
  the record. The sub-crate declares an empty `[workspace]` table
  because this crate is a workspace root, and no `rust-version` because
  cargo-fuzz is nightly-only. Verified: all three build and run clean,
  and the bounded-report assertion was confirmed live by lowering its
  ceiling until it fired.

- [x] **2026-08-20 — Search writer held for the process; Criterion
  benchmarks; declared MSRV.** `SearchEngine::index_case` (and the
  delete/clear paths) built a **new Tantivy `IndexWriter` per call**.
  That allocates the whole 50 MB `WRITER_HEAP_MB` arena and spawns merge
  threads on construction, so every create / update / merge /
  soft-delete paid it synchronously on the request path — ~155 ms per
  indexed document, measured against a fresh index. It was also a
  concurrency hazard: an `IndexWriter` holds the index directory's
  exclusive lock, so taking and releasing it per call left two
  simultaneous writes able to collide on it. The engine now holds one
  `Mutex<IndexWriter>` created in `new()` (~78 ms per document; the
  remainder is the durable `commit()` plus reader `reload()` that
  read-after-write indexing inherently costs — see repo `tasks.md`
  PERF-2 for the open design question). Found by `benches/service_bench.rs`,
  new in the same pass: validation, merge, and search groups over the
  CPU-bound halves of a request, compiled in CI by the new
  `scripts/ci-check.sh bench` stage. `Cargo.toml` also declares
  `rust-version = "1.95"` — the repository's current-stable-minus-three
  floor (`spec/rust-msrv-n-minus-2/index.md`), enforced by
  `scripts/ci-check.sh msrv`. Additionally, `validation::problems` reported an
  over-long array's cardinality violation once and then still walked
  every entry, so a payload with ten thousand blank `subjects` returned
  ten thousand problem strings in one `422` body — a small request
  buying a large response. Each per-entry loop is now
  `.take(MAX_ARRAY_LEN)`: the cardinality problem already rejects the
  payload, so inspecting the tail decides nothing, and bounding the
  **report** is the same input-bounding rule as bounding the work
  (SEC-M1). Pinned by a test. This service is the reference; the roll-out
  to organization / care-pathway / portfolio is repo `tasks.md` SEC-M8b.

- [x] **2026-07-25..27 — Compliance: tamper-evident audit chain,
  read/disclosure auditing, row-level record integrity, GDPR Art. 17
  erasure, external-witness checkpoints, keyed integrity MAC, and the
  SBOM/identification surface.** Ported from the family reference
  implementation in care-pathway, per `spec/compliance` §8.5 step 3 (the
  personal-data services first, since case data is personal data). Full
  detail lives in §12.0/§12.0.1 rather than duplicated here; six new
  endpoints landed (`GET /audit/verify`, `GET /records/verify`,
  `GET /checkpoint`, `POST /checkpoint/verify`, `POST /{pid}/erase`,
  `GET /{pid}/audit/disclosures`, plus service-level `GET /api/compliance`
  and `GET /api/compliance/sbom`) and six migrations
  (`m20260726_000006_compliance` through `m20260727_000011_integrity_mac`,
  §10). This entry exists because none of the above had a §13 task
  record despite being fully landed, tested (DB-gated
  `tests/requests/cases.rs` erasure + record-integrity suites, plus
  DB-free unit tests in every `src/compliance/*.rs` module), and reachable
  — the same "shipped feature with zero spec/13 presence" gap DOC-2 found
  in sibling crates.
- [x] **2026-08-02 — Privacy: masked view + GDPR export (repo tasks.md
  P-3).** Case already honoured the `mask` **obligation** on
  `GET /{pid}` (`mask_case`, landed with the ABAC work — §9); this task
  was narrower than P-1/P-2 by design, adding only what was missing:
  `GET /{pid}/masked` (§6.13, always-redacted, no policy needed) and
  `GET /{pid}/export` (§6.14, the GDPR right-of-access envelope). The
  export reuses the existing `disclosure::action::EXPORT` — already
  declared in `disclosure.rs`'s action vocabulary, unused until now — for
  its §164.528 accounting, the same machinery `GET /{pid}` already used
  for reads. `export_case` lives beside `mask_case` in
  `controllers/cases.rs` rather than a new `src/privacy.rs` module,
  matching how masking was already organised in this crate (unlike
  organization/care-pathway, which each own a dedicated module).
  The end-to-end obligation proof needed its **own test binary**
  (`tests/export_masking.rs`), separate from the pre-existing
  `tests/masking.rs` (the SEC-G2/G3 concealment proof) — both set
  process-wide `policy()`/`require_auth()`/`compliance::audit_reads()`
  `OnceLock`s, and sharing one binary let the second test's boot silently
  win the race and starve the first of its own policy, so both files
  must stay separate to keep either one meaningful.
  *Verified:* 34 DB-gated request-suite + 2 dedicated masking/export
  binaries (1 each) + 2 enforcement + 1 outbox-audit green vs Postgres
  18; 193 lib tests; fmt + clippy clean.
- [x] **T-6 (Tantivy full-text/fuzzy/phonetic search — S-3).** Transfers
  the care-pathway/organization Tantivy pattern (repo tasks.md S-1/S-2):
  `src/search/index.rs` (`CaseIndexSchema`/`CaseIndex` — `pid` STORED;
  `title`/`alternate_titles`/`title_phonetic`/`identifiers`/`keywords`/
  `subjects`/`agency_name` TEXT; `case_number`/`agency_id`/`case_type`/
  `status`/`active` STRING exact-match) and `src/search/mod.rs`
  (`SearchEngine`: `search`/`fuzzy_search`/`phonetic_search`/
  `search_page`/`candidates`). Replaces the Postgres `ILIKE` title search
  (`GET /search?q=`, now `?fuzzy=`/`?phonetic=` too, with the true
  `X-Total-Count` from Tantivy's `Count` collector — since replaced by
  cursor paging with no total, §3 item 2) and the capped
  1000-row `check-duplicates` scan (now blocked on up to 200
  fuzzy-title/phonetic/exact-identifier candidates from the index —
  subjects, the involved-party field, is the defining attribute made
  searchable). Indexing is wired into
  `streaming.rs`'s `*_and_emit` seam (best-effort, after the write
  commits) so no write path can skip it; `tasks/search.rs` adds the
  `search_reindex` CLI task plus a boot-time rebuild-if-empty. An
  unavailable index is a `503` on both endpoints, never silently "no
  results". Every returned `pid` still passes through the existing
  record-level ABAC `read_visibility` concealment (§10/§12) before it
  reaches a caller — the index is a candidate generator, not an
  authorization boundary. (Repo tasks.md S-3.)
- [x] **SEC-G8 (security): default-off exposure pin.** A named unit test
  pins that with `CASE_REQUIRE_AUTH` off (the shipped default) the sensitive
  reads — a case's PII, the audit trail, and the governed `subject_of` links
  (§10) — are open without a token, so activation is a **tracked release
  gate** (see `agents/share/security.md` §4) and the default can't be flipped
  to "secure" silently. (Repo tasks.md Phase 5 SEC-G8.)

- [x] **SEC-G2/G3 (security): record-level authz + masking on every read.**
  `list` / `search` / `check-duplicates` now omit cases a caller may not
  read (concealment, §10/§12), and FHIR `read` / `search` apply the same
  record-level ABAC + `mask` obligation as the native `GET /{pid}` (they
  previously took no caller). Shared `auth::read_visibility`; `mask_case`
  now `pub(crate)`; DB-gated `tests/masking.rs` proves the concealment on
  list / native GET / FHIR read. (Repo tasks.md Phase 5 SEC-G2/G3.)
- [x] **SEC-M1 (security): input-size caps close the O(n·m) matcher DoS.**
  `validation::problems` now `422`s oversized payloads *before* store/match:
  scalar text fields capped at `MAX_TEXT_LEN` = 1024 chars, arrays at
  `MAX_ARRAY_LEN` = 256 entries, per-array string entries at
  `MAX_ITEM_LEN` = 512 chars (report-everything, `src/validation.rs`).
- [x] **SEC-B5 (security): lock merge participants against a concurrent
  race.** The merge handler already `422`s `main == duplicate`; the
  merge path (`streaming::merge_and_emit`; under both transports since
  CS-M1, originally `outbox` only) now also locks both
  participant rows `FOR UPDATE` (pid-ordered, deadlock-free) and re-checks
  the duplicate is still active before writing, so two concurrent merges of
  the same duplicate cannot both apply (the loser fails closed). (Repo
  tasks.md Phase 5 SEC-B5.)
- [x] **SEC-G1 (security): authorise + audit the governed bulk-links read.**
  `GET /api/cases/links` dumped every `subject_of` (case → person) edge
  with only the coarse blanket-read gate and no audit — a cross-case
  enumeration of the highest-governance §12 edge. It now authorises the
  bulk dump as a privileged governed read
  (`authorize_record(Action::Destructive, …)`; default policy admits only
  `svc`/`admin`) and writes a `links_bulk_read` audit row. DB-gated
  `bulk_links_requires_elevated_authority` (401/403/200). (Repo tasks.md
  Phase 5 SEC-G1.)
- [x] Title search — `GET /search?q=` Tantivy full-text/fuzzy/phonetic
  search (§13 T-6, 2026-08-02), replacing the earlier Postgres `ILIKE`.
- [x] Event streaming + audit log on CRUD — `audit_logs` table +
  best-effort row per create/update/delete (`models/audit_logs.rs`);
  in-memory event stream (`streaming.rs`); read at `/audit/recent`,
  `/{pid}/audit`, `/events/recent`. **Durable event bus Phase 1
  implemented** (in-memory canonical `Envelope` + `EventPublisher` seam
  per [`agents/share/event-bus.md`](../../../agents/share/event-bus.md)
  §4–§5): the publish path builds a versioned `Envelope` (`event_id`,
  `schema_version` 1, `entity` `"case"`, `kind`, `pid`, `seq`, `actor`,
  `name`) behind an `EventPublisher` trait with an `InMemoryPublisher`
  ring buffer; `/events/recent` returns the flat `EventView` projection
  (`{kind, pid, name, seq}`).
- [x] **Durable event bus — Phase 2 (transactional outbox).** Copy-adapted
  from the organization **reference**
  ([`agents/share/event-bus.md`](../../../agents/share/event-bus.md) §3–§8).
  New `event_outbox` table (`migration/…_000004_event_outbox`: `PkAuto id`,
  `event_id UUID UNIQUE`, `entity`, `entity_pid`, `kind`, `occurred_at`,
  `actor`, `schema_version`, `payload JSONB`, `published_at`, partial index
  on unpublished rows); SeaORM entity `models/_entities/event_outbox.rs`;
  `models/event_outbox.rs` with the **pure** DB-free
  `OutboxInsert::from_envelope` mapping (unit-tested),
  `insert_on(&impl ConnectionTrait)`, `recent(db, limit) → Vec<EventView>`,
  and the relay poll/ack (`unpublished`/`mark_published`, unused until
  Phase 3). New `EventTransport`/`transport()` selector + `OutboxPublisher`
  in `src/streaming.rs`, plus transport-aware
  `create_and_emit`/`update_and_emit`/`delete_and_emit`/`merge_and_emit`
  used by **both** the native (`controllers/cases.rs`) and FHIR
  (`controllers/fhir.rs`) controllers. The model write helpers
  (`create`/`update_data`/`soft_delete`) are now generic over
  `sea_orm::ConnectionTrait`, so the `outbox` path runs the entity write
  **and** the `event_outbox` insert on one `db.begin()` transaction (crash
  can't persist one without the other); `memory` keeps the ring buffer, no
  tx. Gated by `CASE_EVENT_TRANSPORT` (default `memory` ⇒ behaviour and
  existing tests unchanged). Case data is personal data, but the outbox
  stores the same envelope the ring buffer already carries — no new
  exposure, just durability. Tests: DB-free envelope→row mapping
  (create/update/delete/merge fields, non-UUID pid rejected),
  transport-string parse; DB-gated (`tests/requests/event_outbox.rs`,
  `#[ignore]`) atomicity — one tx writes case + exactly one outbox row, a
  rollback drops both.
- [x] **Durable event bus — Phase 3 (relay + retention).** Copy-adapted
  from the organization **reference** (`src/relay.rs`). A background loop
  (`crate::relay::spawn`, started from `App::after_routes`) drains
  `event_outbox` (`unpublished` → `EventSink::send` → `mark_published`,
  at-least-once, per-pid order preserved) and periodically purges rows
  with `published_at < now() - CASE_EVENT_RETENTION_DAYS`. The default
  `LoggingSink` is the no-broker dev/CI sink; the `EventSink` trait is the
  seam. Gated by transport=`outbox` **and** `CASE_EVENT_RELAY` (both off
  by default ⇒ no loop, behaviour unchanged); interval via
  `CASE_EVENT_RELAY_INTERVAL_SECS`. Tests: logging/capturing sink send
  contract + config-default parsers (DB-free).
- [x] **Durable event bus — Phase 3, `FluvioSink` (BUS-1).**
  *(done 2026-08-03)* The real-broker `impl EventSink`, behind this
  crate's own `fluvio` Cargo feature (off by default — the dependency
  tree and boot behaviour of a default build are unchanged). One
  producer per topic (`fluvio::Fluvio::connect_with_config` +
  `topic_producer`, held for the sink's lifetime), partitioned by record
  `pid` per §7. Config: `CASE_FLUVIO_ENDPOINT` (the broker's SC address;
  unset ⇒ `LoggingSink`, unchanged default behaviour) and
  `CASE_EVENT_TOPIC` (default `mxi-case-events`). **No silent fallback**:
  an endpoint configured **without** the `fluvio` feature refuses to
  start the relay at all (logged at `error`), rather than a
  `LoggingSink` masquerade that would mark outbox rows `published_at`
  without ever reaching the broker the operator asked for — the same
  shape as the family's artifact-store "no fallback on an explicit
  backend choice" rule (`agents/share/bulk-import-export.md` §12). The
  initial connection retries indefinitely rather than falling back, for
  the same reason. `compose.fluvio.yaml` + `ci/fluvio/`
  provision a local SC+SPU broker (Fluvio's own documented Docker
  Compose layout, translated to this repo's Podman conventions) for
  opt-in manual runs; **not** wired into any automated CI stage. Tests:
  `cargo build`/`clippy --all-targets -D warnings`/`fmt --check` clean
  under both default features and `--features fluvio` (the real `fluvio`
  0.50 API compiling is the actual verification of correct usage — no
  web-search guess went unverified); `tests/fluvio_relay.rs` is a
  `#![cfg(feature = "fluvio")]`-gated, `#[ignore]`d round-trip
  (enqueue → `FluvioSink` → `drain_once` → assert `published_at`) with
  its run command documented inline — it needs a live broker, which no
  automated run in this repo stands up, so it is verified by compiling
  under the feature, not by an actual execution (same posture as
  person's `s3_round_trip_against_a_live_endpoint`, BLK-4). SOUP register
  updated. **BUS-2** (link-graph Fluvio consumer) and **BUS-3** (roll
  `FluvioSink` to the other nine services) have both since landed
  2026-08-03 — see the family capability matrix
  ([`agents/share/overview.md`](../../../agents/share/overview.md)); no
  deployment yet points `CASE_FLUVIO_ENDPOINT` at a live broker, which is
  the one thing genuinely still open here.
- [x] Prometheus metrics — `GET /metrics.prom` (root-mounted, public
  under enforcement) renders a process-wide registry
  (`src/metrics.rs`, `controllers/metrics.rs`) in text-exposition format:
  four CRUD counters (`case_created`/`updated`/`deleted`/`merged_total`)
  incremented in the cases controller, plus an `http_requests_total`
  label vec. Documented in OpenAPI under `observability`. Parity with the
  older Axum services.
- [x] Privacy controls if any restricted fields appear. *(closed
  2026-08 professionalization audit — landed 2026-08-02, was already
  partially true before this checkbox was ever ticked: `mask_case`
  (`src/controllers/cases.rs`) redacts `subjects` / `identifiers` /
  `same_as` / `case_number` and is wired to the ABAC `mask` obligation
  on `GET /{pid}`; the 2026-08-02 pass added the always-masked
  `GET /{pid}/masked` view and the audited `GET /{pid}/export` GDPR
  envelope — see CHANGELOG "Added — Privacy: masked view + GDPR export
  (2026-08-02)" and `tests/export_masking.rs`.)*
- [x] Record merge — `POST /merge` folds a duplicate into a survivor
  (union fields, former-title alias, soft-delete, `merge_records`
  history + snapshot, `Merged` event); pure `src/merge.rs`;
  `/merges/recent`. Front-end merge action is a follow-up.
- [x] OpenAPI/Swagger — hand-written `src/openapi.rs` (matcher DTO is
  dependency-light, so no utoipa, matching the organization service)
  served at `/api-docs/openapi.json` + `/swagger-ui` by
  `controllers/docs.rs`.
- [x] Payload validation — `src/validation.rs` checks `title`,
  `opened_date` (ISO-8601 `YYYY` / `YYYY-MM-DD` with calendar-range
  checks), non-blank identifier values, and non-blank `subjects` /
  `keywords`; `422` with all problems reported together.
- [x] Request-level integration tests (Postgres) — landed
  `#[ignore]`-gated; wiring a DB-backed run into CI remains.
- [x] **CI: actually run the gated request tests.** *(resolved
  2026-08-01, repo-wide.)* This crate is now enrolled in
  [`ci/db-suites.txt`](../../../ci/db-suites.txt); the `test-db` CI stage
  runs `scripts/ci-check.sh test-db case/case-service-with-axum` — which
  is `cargo test -- --ignored` against the CI Postgres service — so the
  `#[ignore]`-gated request/erasure/record-integrity/outbox suites
  execute on every push, not just locally.
- [x] Token verification consuming the auth-service's published key —
  `src/auth.rs` embeds `authentication-verifier`; offline verification via
  a process-wide `Verifier` (env-configured `CASE_PASETO_KEYS` /
  `CASE_TOKEN_ISSUER` / `CASE_TOKEN_AUDIENCE`); `AuthUser`/`MaybeAuthUser`
  extractors; `/whoami` protected; audit `actor` stamped from the token.
  - [x] Switch the credential to PASETO v4 public (Ed25519) per
    [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)
    (source of truth; supersedes the RS256-JWT + JWKS model): verifier
    consumes the auth-service's published Ed25519 key(s)
    (`Verifier::from_paseto_keys_value` / `from_paseto_keys_url`), same
    `Claims` shape (`kid`/`iss`/`aud`/`exp`; footer carries `kid`).
  - [x] Blanket `/api/*` enforcement — `CASE_REQUIRE_AUTH` flag +
    `auth::enforce` middleware wired in `App::after_routes` (off by
    default; public paths exempt; un-gated `enforce`/`parse_bool` unit
    tests + DB-gated request test). Family contract
    [`agents/share/jwt-enforcement.md`](../../../agents/share/jwt-enforcement.md).
    Case data is personal data, so this is the access-control gate.
  - [x] paseto-keys-over-HTTP fetch at boot — done 2026-07-04.
    `CASE_PASETO_KEYS_URL` set (non-blank) ⇒ `auth::init` (called from
    `App::after_routes`, before serving) fetches the published key set
    once via `Verifier::from_paseto_keys_url` (verifier `fetch` feature);
    success ⇒ fetched key set wins over `CASE_PASETO_KEYS`
    (`tracing::info!`), failure ⇒ `tracing::warn!` + fall back to the env
    path (the service always boots); unset/blank ⇒ prior behaviour
    unchanged. No refresh loop (rotation-triggered refetch → §16). Tests:
    a `#[tokio::test]` local ephemeral-port HTTP listener proves the
    fetch-built verifier accepts a token signed by the served key, and a
    fast-failing URL (`http://127.0.0.1:1/`) proves fallback without
    panic. Activating the enforcement flag remains an operations
    decision.
- [x] **Cross-service entity links (write side) — LANDED (case is the
  reference; `cross-service-linking.md` rollout step 2 deviation, §11).**
  See §5, §8.6, §9, §10 (§12.1) and
  [cross-service linking](../../../agents/share/cross-service-linking.md).
  Case owns the `subject_of` (case → person) edge — the
  highest-governance v1 kind. (The design nominally names person + worker
  `same_identity` for step 2, but those are older axum-style services with
  no event bus; case is the first axa service that both *originates* a v1
  edge AND has the durable-bus outbox to emit `linked`/`unlinked` — so it
  ships the write side first. person/worker `same_identity` awaits their
  own event infrastructure.)
  - [x] Migration `m20220101_000005_entity_links` creating the
    `entity_links` table (§4.1 schema: `id UUID` pk, `from_pid`, `kind`,
    `to_ref`, `role`, `confidence`, `provenance`, `valid_from`,
    `valid_to`, `deleted_at`) with the
    `UNIQUE (from_pid, kind, to_ref, valid_from)` upsert key — declared
    `NULLS NOT DISTINCT` so a null `valid_from` still collides on
    re-assert (Postgres 15+), making the upsert idempotent. (`…_000004`
    was already the `event_outbox` migration.)
  - [x] `EntityRef` / `EdgeKind` contract — **depended on** the shared
    `entity-ref` crate (`entity_ref::{EntityRef, EntityType, EdgeKind}`)
    rather than copied per project. The `permits(from, to)` /
    `is_symmetric` / `is_temporal` registry is reused as the validator.
  - [x] `SeaORM` entity `models/_entities/entity_links.rs` + model
    `models/entity_links.rs` (`NewEdge`, idempotent `upsert` on the
    unique key with revive-on-reassert, `list_active`, case-scoped
    `find_active`, `soft_delete`), generic over `ConnectionTrait` so the
    outbox path shares the handler transaction.
  - [x] Link endpoints `POST` / `GET` / `DELETE`
    `/api/cases/{pid}/links` (`controllers/links.rs`); create/upsert is
    optimistic (no cross-service call) and admits exactly `subject_of`
    (case → person) — every other kind/endpoint pair is `422`
    (DB-free-tested).
  - [x] Emit `linked` / `unlinked` events on the existing event envelope
    via the transactional `link_and_emit` / `unlink_and_emit` seam (edge
    detail in the new additive `Envelope::data`; no new transport, no
    `SCHEMA_VERSION` bump; `EventView` projection byte-identical for
    existing kinds).
  - [x] **Governance (§12.1, [cross-service linking §10](../../../agents/share/cross-service-linking.md)):**
    both create AND read authorise at the "read the case" level
    (`auth::authorize_record` on the loaded case, so never more
    permissive than `GET /api/cases/{pid}`); every create/withdraw
    writes an audit row (`linked` / `unlinked` action, `actor` from
    token). The "denied read is indistinguishable from no-such-edge"
    refinement landed via T-9 (§13, 2026-09-04): a record-level deny on
    the single-case link endpoints is now `404`, matching care-pathway's
    `continues_as` precedent. Per-record **masking** of the edge remains
    a follow-up — v1 leans on the blanket write/destructive guard + the
    case-level record check.
  - [x] Partition guard: `entity_links` live only in their own table +
    events; they are never projected into the matcher input (§5).
  - **Acceptance:** DB-gated (`tests/requests/entity_links.rs`,
    `#[ignore]`) create → list → delete round-trip asserts a `linked`
    then `unlinked` event on `/events/recent`, plus idempotent re-assert
    and the `same_identity` → `422` reject; DB-free unit tests
    (`controllers/links.rs`, `streaming.rs`) pin the accept/reject
    validation matrix and the `data`-carrying envelope with the frozen
    projection.
- [x] **Bulk import / export (BLK-5, landed 2026-08-03).** See §8.7 and
  the family contract
  [bulk import / export](../../../agents/share/bulk-import-export.md).
  Async, job-based on the axa `worker` feature. JSONL + CSV only (no
  Parquet, no S3 — §8.7 "Formats").
  - [x] Migrations `m20260803_000012_review_queue` (new to this crate;
    `provenance` from the start) and `m20260803_000013_bulk_jobs`
    (`src/models/bulk_jobs.rs`, `src/models/review_queue.rs`).
  - [x] Five endpoints (`src/bulk/handlers.rs`):
    `POST`/`GET /api/cases/import[/{id}]`,
    `POST`/`GET /api/cases/export[/{id}]`, `GET /api/cases/bulk-jobs`.
    `POST /import` is a declared destructive named POST
    (`auth::DESTRUCTIVE_POST_SUFFIXES` already listed `/import` ahead of
    this rollout); the privileged export paths are gated explicitly in
    the handler (§8.7).
  - [x] `BulkJobWorker` (`src/bulk/worker.rs`, registered in
    `app.rs::connect_workers`) draining `queued → running →
    completed|completed_with_errors|failed`.
  - [x] JSONL (`src/bulk/jsonl.rs`, lossless reference) + CSV
    (`src/bulk/csv.rs` + `columns.rs`, flattening per §8.7).
  - [x] Per-row import pipeline (`src/bulk/pipeline.rs`) reusing the
    single-create validators (`src/validation.rs`) + case-matcher + the
    (new) review queue: stable-key (§8.7) upsert in place, else
    duplicate detection → review queue with `provenance = import`;
    events + audit not bypassed (`streaming::create_and_emit`/
    `update_and_emit`); `dry_run` supported. Sequential idempotency only
    at the time; concurrent importers are serialized since SEC-B3
    (2026-11-08, §8.7 "Concurrency").
  - [x] Per-row error report (`src/bulk/error_report.rs`, CSV) with
    `row_number, field, code, message` (`code`: `parse`, `validation`,
    `forbidden` or `database`); one bad row never aborts the
    load; counts reconcile (`rows_total = created + upserted + errored`,
    with `rows_to_review <= rows_created`).
  - [x] **Governance ([bulk import / export §8](../../../agents/share/bulk-import-export.md),
    §8.7, §12 / §12.1):** export masked by default (reusing
    `controllers::cases::mask_case`); full / unmasked or
    `include_soft_deleted` export requires elevated (Destructive)
    authorisation checked at submission; **every** export writes an
    `audit_logs` row (`actor`, filter, format, row count, masking
    profile — even for zero rows) and the write **gates delivery**
    (SEC-B8). The submitter's record-level decisions were added
    2026-12-24 (§8.7).
  - **Acceptance (all DB-gated, `src/bulk/pipeline.rs::db_tests` +
    `src/models/bulk_jobs.rs::db_tests`):**
    `import_is_idempotent_on_the_agency_case_number_key` (re-submitting
    the same file upserts to the same state, no duplicates);
    `invalid_row_is_reported_not_fatal` (a per-row error-report test —
    one bad row skipped + reported, good rows commit);
    `keyless_row_with_a_likely_duplicate_creates_and_queues_for_review`
    (a keyless likely-duplicate row is created *and* lands in the review
    queue with `provenance = import`); `csv_import_creates_a_keyed_row` +
    `export_round_trips_through_{jsonl,csv}` (both formats round-trip);
    `export_masks_by_default_and_full_is_unmasked` (masked-vs-full
    export); `export_rejects_include_soft_deleted`; and
    `idempotent_resubmit_returns_the_same_job` /
    `keyless_submit_is_never_deduped` (SEC-B9 idempotency-key dedupe).
    Job lists and keys were scoped to the submitter 2026-12-24 (§8.7;
    `a_bulk_job_is_its_submitters_own` in `tests/bulk_record_level.rs`).
- [x] **FHIR R5 API** (`Task` default; `CarePlan` roadmap) — adopt the
  family contract ([`agents/share/fhir.md`](../../../agents/share/fhir.md)).
  **Done:** `src/fhir/{mod,resources,search}.rs` + mounted
  `src/controllers/fhir.rs` (`routes()` in `app.rs`) implement read /
  create / update / delete / search at `/fhir/Task{,/{id}}` +
  `GET /fhir/metadata`, copy-adapted from the organization reference.
  `case_matcher::Case` → `Task`: `title`→`description`, `status`→`status`,
  `priority`→`priority`, `case_type`→`code`, agency-scoped `case_number`
  (with `agency_id`/`agency_name` in `assigner`)→`identifier`,
  `identifiers`→`identifier` (scheme↔system round-trip), first `subjects`
  entry→`for`. Documented lossy gaps: `alternate_titles`, `opened_date`,
  `keywords`, `same_as`, `in_language`, and 2nd+ subjects are not carried;
  `Closed`/`Resolved` status collide on `completed`; `Low` priority
  resolves to `Normal`; `Custom` status label is dropped. Writes reuse the
  native model helpers + audit + event/metrics; `/fhir/*` sits behind the
  blanket auth+ABAC guard. DB-free unit tests: scheme round-trip, DTO↔Task
  round-trip, missing-`description` rejected, search predicates,
  `CapabilityStatement` param drift-guard. **Subject-reference masking is
  DEFERRED** (see below) — the crate has no field-masking layer today.
  **Best-effort mapping** (§3, `low` fidelity — a governmental case has
  no exact FHIR analog): map the stored `case_matcher::Case` DTO (§5) to
  a FHIR **`Task`**: `title` → `description`, agency-scoped `case_number`
  (with `agency_id`/`agency_name`) → `identifier`, `status` → `status`,
  `priority` → `priority`, `case_type` → `code`, subject person (the
  `subject_of` cross-service link, §8.6) → `for`/`focus`. New `src/fhir/`
  module (resource structs, `to_fhir_task`/`from_fhir_task`,
  `FhirOperationOutcome`, searchset `Bundle`, search-param parsing) + a
  mounted `src/controllers/fhir.rs` (`routes()` in `app.rs`): read /
  create / update / delete / search at `/fhir/Task{,/{id}}` +
  `GET /fhir/metadata` `CapabilityStatement`. Reuses native model helpers
  (`models/cases.rs`), validators (`src/validation.rs`), event/audit
  (`src/streaming.rs`, `models/audit_logs.rs`), and the blanket
  auth+ABAC guard (§12.1; `/fhir/*` guarded, not on the public
  allow-list, action derived from HTTP method).
  - [x] **Elevated governance ([fhir §8](../../../agents/share/fhir.md),
    [cross-service linking §10](../../../agents/share/cross-service-linking.md)):**
    the `for`/subject person reference inherits the `case ↔ person`
    (`subject_of`) sensitivity — access control + audit on read AND
    write, and the subject reference is masked for unauthorised callers
    (who must not even learn the edge exists). *(closed 2026-08
    professionalization audit — done as SEC-G2/G3: record-level ABAC
    (`crate::auth::authorize_record`) + the `mask` obligation gate the
    FHIR `read` handler (`src/controllers/fhir.rs` ~L91–136) and the
    `search` handler (~L273–328), matching the native
    `GET /api/cases/{pid}` contract — a denied caller gets `403`
    (`404`-style concealment is the native list/search path's
    treatment, not FHIR's) and a `mask`-obligation allow redacts
    `Task.for`. Pinned by the DB-gated `tests/masking.rs`. See
    CHANGELOG "SEC-G2/G3: record-level authorization + masking on every
    read path" under `[0.2.0]`.)*
  - [x] Supported search params (§6, reflected in the
    `CapabilityStatement`): `_id`, `_lastUpdated`, `_count`,
    `identifier`, `status`, `priority`. *(closed 2026-08
    professionalization audit — implemented in `src/fhir/search.rs`
    (`FhirTaskSearchParams`: `_id`, `_lastUpdated` accepted-and-ignored,
    `_count`, `identifier` as a token `system|value`, `status`,
    `priority`), matching the doc-comment's declared subset, which is
    what the `CapabilityStatement` reflects.)*
  - **Acceptance:** DTO↔`Task` round-trip; each interaction (read /
    create / update / delete / search); search → searchset `Bundle`;
    `OperationOutcome` on 404 / 400 / 422; `CapabilityStatement` matches
    the mounted routes; and a subject-reference masking test (an
    unauthorised caller neither sees the subject reference nor learns the
    edge exists).

- [x] **Fix: fresh-Postgres `db migrate` failed in the `event_outbox`
  migration (2026-07-18).** The axa `create_table` helper pluralizes
  table names (`cruet::to_plural`: `event_outbox` → `event_outboxes`),
  so the migration's own index DDL (`ON event_outbox`) failed and
  rolled the whole fresh migrate back — no tables were ever created.
  The migration is now explicit SQL creating exactly `event_outbox`
  (matching the `SeaORM` entity), `IF NOT EXISTS`-guarded; same
  migration name (the old form could never have applied anywhere).
  Found and fixed family-wide from the patient-flow implementation
  round; verified by a live fresh-database migrate. Every other table
  this crate creates via the helper is already plural (no-op).

- [x] **Doc drift: stale MSRV 1.95 / N-3 reference (2026-09-06).** The
  2026-08-20 entry above said `rust-version = "1.95"` and "current
  stable minus three," matching the repository's MSRV policy at the
  time it was written. The policy has since tightened to **N-2**
  (`spec/rust-msrv-n-minus-2/index.md`), and `Cargo.toml` already
  declares `rust-version = "1.96"` — the entry above is left as-written
  (it is a dated record of what was true then) rather than edited to
  claim a value it never actually set; this entry is the correction,
  matching the pattern already used for `CHANGELOG.md`'s equivalent
  fix. No behaviour change; `Cargo.toml`, `ci/msrv.txt`, and
  `scripts/ci-check.sh msrv` all already agreed on 1.96 before this
  entry — only the prose here was stale.

## 14. Implementation status

Done: axa boot; persistence on sqlx with every statement a
compile-checked `query!` literal in `src/models/` and plain-SQL
`sqlx::migrate!` migrations (§10, CASE-SQLX); CRUD with `422` validation on
create/update (blank `title`, `opened_date` format, non-blank
identifier / subject / keyword, all problems reported together);
Tantivy full-text/fuzzy/phonetic search; `/match`, `/check-duplicates`, and `/merge`
(record merge + history) embedding case-matcher; field masking
(`mask_case`) + the masked view + audited GDPR export, wired to the ABAC
`mask` obligation; audit log + in-memory
event streaming on every CRUD/merge (`/audit/recent`, `/{pid}/audit`,
`/events/recent`, `/merges/recent`); offline PASETO v4 public token
verification (`AuthUser`/`MaybeAuthUser`, `/whoami`, audit `actor` from
the token) with boot-time key-set fetch over HTTP
(`CASE_PASETO_KEYS_URL`; fetched key set wins, env fallback, always
boots);
OpenAPI 3 doc + Swagger UI (`/api-docs/openapi.json`, `/swagger-ui`);
Prometheus metrics (`/metrics.prom`, root-mounted + public, CRUD counters
+ HTTP request label vec); bulk import/export (BLK-5, JSONL + CSV,
`src/bulk/`, §8.7); cross-service `subject_of` entity links (write side,
§8.6, the family reference implementation); durable event bus Phases
1–3 including the `FluvioSink` real-broker sink behind the `fluvio`
feature (BUS-1); FHIR R5 `Task` CRUD + search (§9, §13); the compliance
suite — tamper-evident audit chain, read/disclosure auditing, row-level
record integrity, GDPR Art. 17 erasure, external-witness checkpoints,
keyed integrity MAC, SBOM/build-provenance (§12.0/§12.0.1); DB-free tests
+ gated request-level tests + gated bulk-pipeline tests; green build +
clippy; enrolled in CI's `test-db` stage (`ci/db-suites.txt`).

## 15. Roadmap

v0.1 (here): CRUD + title search + matching + merge + audit + streaming
+ OpenAPI + offline PASETO v4 public token verification per
[`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)
(source of truth; supersedes the RS256-JWT model) + boot-time
paseto-keys-over-HTTP fetch (`CASE_PASETO_KEYS_URL`, fetched key set wins,
env fallback). v0.2: Tantivy full-text/fuzzy/phonetic search + durable
event bus Phases 1–2 — **done**. v0.3: privacy controls (masking + GDPR
export — done 2026-08-02) + blanket
`/api/*` enforcement — **done**; durable bus Phase 3 (relay loop + the
`FluvioSink` real-broker sink, BUS-1) — **done 2026-08-03**. Also
landed, not originally scoped into a version line: cross-service
`subject_of` links (§8.6, 2026-07-10, the family reference), the
compliance suite — audit chain, erasure, row-level integrity,
checkpoints, keyed MAC, SBOM (§12.0/§12.0.1, 2026-07-25..27), FHIR R5
`Task` CRUD/search (§9, §13), and bulk import/export (§8.7, BLK-5,
2026-08-03).

## 16. Open questions

- Normalise subjects / identifiers into their own tables once search
  lands?
- Real-time duplicate check on create (409) vs the explicit endpoint?
- Key-set refresh: the boot-time paseto-keys fetch is once-only — add a
  rotation-triggered refetch (e.g. on `UnknownKid`) or a periodic
  refresh loop?
- **Bulk artifact storage: S3 backend.** `src/bulk/store.rs`'s
  `ArtifactStore` trait is async specifically to make this additive
  later (care-pathway's `S3ArtifactStore` is the template); not built in
  this rollout (out of BLK-5's scope).

## 17. References

- The case-matcher spec; axa; schema.org case-management vocabulary.

## 18. Change control

Update this spec with any behavioural change; bump `CHANGELOG.md`.

### Duplicate candidates among namesakes

Duplicate detection scores up to 200 search candidates. When there are 200 it
MUST also score every case not deleted with exactly the probe's title,
ignoring case, up to 1,000, with a warning at that limit. A duplicate check
returns at most 200 results.
