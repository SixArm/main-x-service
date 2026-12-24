## 6. Functional Requirements

### 6.1 Identity management

- Create / read / update / soft-delete event records.
- Multiple identifiers per event (typed, system-qualified).
- Status transitions tracked via the audit log.
- Automatic event publish on every CRUD.

### 6.2 Matching

Algorithm reference: [`agents/matching.md`](../agents/matching.md).

**Every pair is scored by the `event-matcher` crate** (§13 T-16,
2026-11-09), through the adapter below: the service's **score**,
**`is_match`**, **quality** and **evidence** are the matcher's
`MatchResult`. The matcher's `match_threshold` is set from
`MatchingConfig::threshold_score` (default `0.85`); its other settings
are the matcher's defaults (weights in the matcher spec §5–§7). The
score is renormalised over the components **both** events hold, so a
component either lacks is skipped, not scored `0`. Until T-16 the
service scored pairs itself and counted absent components as `0`: two
identical events with no identifier reached `0.75`, under the
threshold, and real-time detection caught almost nothing.

Breakdown (`score_breakdown`, schema `MatchScoreBreakdown`): the
matcher's components, each `null` when not compared — `name_score`,
`name_phonetic_score`, `start_date_score`, `end_date_score`,
`location_score`, `category_score`, `country_code_score`,
`event_ids_score`, `organizer_score`, `performers_score`, `url_score`,
`relationships_score`, `tags_score`. This **replaces** the service's
old eight-field breakdown (whose `performer_score`, `attendee_score`
and `identifier_score` are gone; the matcher does not compare
attendees), so that the breakdown always explains the score it sits
beside.

Match quality, from the matcher's confidence band:

| Quality | Matcher band | Score |
|---|---|---|
| `certain` | `High` | ≥ 0.90 |
| `probable` | `Medium` | ≥ 0.75 |
| `possible` | `Low` | < 0.75 |

**Match evidence** ([match-evidence.md](../../../agents/share/match-evidence.md)).
Every match result (the `409` body, `check-duplicates`, `match`, batch
items) carries `evidence`: `weight_bits`, `fields_compared`,
`contradictions`, `strength` (`proven` / `consistent` / `contradicted`
/ `non_match`) and the per-term `components`. Evidence names components
and carries bits, never a field value, so it is safe on any path the
record itself is; a contradiction's field is `identifier:<scheme>`, and
for the service's own identifier types the scheme is
`other:<type>@<system>` — the system URI, which the masked view also
shows, never the value. The adapter scopes those schemes by `system`
because the service's identity is `(type, system, value)`: two systems'
references are two namespaces, not a conflict.

**Value frequencies** (match-evidence.md §7). The name is event's one
frequency-adjusted component: agreeing on a common name gives fewer
bits than the matcher's table default. Shares are counted by the
service (`src/matching/frequencies.rs`) over active records, mapped
through the adapter and `frequency_key("name", …)` (primary and
alternate names, once per record), divided by the population. Below
`MIN_FREQUENCY_POPULATION = 1 000` records no shares are used
(`NoFrequencies`): a share from a small population is noise.

- The batch scan counts from the events it loaded.
- Create / `check-duplicates` / `match` use a cached table in
  `AppState`, rebuilt **lazily in the background** when older than ten
  minutes: a request starts the rebuild (one at a time) and matches
  with the table it has, or none before the first build lands, so no
  request ever waits on a scan. The scan pages by id
  (`EventRepository::list_active_names`, 5 000 a page) and stops at
  `FREQUENCY_SCAN_CAP = 200 000` records; above the cap the table is a
  sample of the first 200 000 by id.

#### Interoperability with `event-matcher`

The service embeds the sibling `event-matcher` crate (declared in
`Cargo.toml`) and re-exports it from `src/matching/mod.rs` as
`matcher_lib`. The matcher crate is the **canonical reference
algorithm** — it carries an `EventCategory` enum (24 schema.org/Event
subtypes plus `Other(s)`), `EventIdScheme` for ticketing-system IDs
(Eventbrite, Meetup, Ticketmaster, Songkick, Bandsintown, Facebook,
Luma, Wikidata, Google Calendar, iCalendar UID), per-field weight
renormalisation, and Haversine + Gaussian-decay geo scoring that the
in-service matcher does not duplicate.

Bridge: [`src/matching/adapter.rs`](../src/matching/adapter.rs) exposes
`to_matcher_event(&service::Event) -> event_matcher::Event`. The
projection lifts the service's schema.org/Event-shaped record into
the matcher's flat builder shape, including the typing conversions
the two crates disagree on:

- Time fields: `DateTime<Utc>` → RFC 3339 strings for `start_date`,
  `end_date`, `door_time`, `previous_start_date`
- `event_status` → matcher `EventStatus` (`Completed` collapses to
  `EventScheduled` — no matcher counterpart)
- `event_attendance_mode` → matcher `EventAttendanceMode`
  (`Offline` → `OfflineEventAttendanceMode`, …)
- `event_type` → matcher `EventCategory` via `map_event_type`; the
  service's operational subtypes (`Appointment`, `Encounter`,
  `Shift`, `Incident`, `Generic`, `Session`, `Course`) flow through
  as `Other(name)` so the scheme name still participates in
  `(scheme, value)` equality
- `Location`: matcher takes a single `Location` struct; the service
  carries `Vec<Location>` (`Place`, `PostalAddress`, `Virtual`,
  `Text`). The first populated entry is dispatched variant-aware:
  `Place` → venue name + address + lat/lon; `Virtual` →
  `virtual_url` + venue name; `PostalAddress` → address only;
  `Text` → venue name only
- `organizers: Vec<Party>` → first non-empty `Party.name` →
  matcher `organizer` (single string)
- `performers: Vec<Party>` → `Vec<String>` of names
- `identifiers[]` mapped via `map_identifier_scheme`: `system` URI
  hints win (matches `eventbrite`, `meetup`, `ticketmaster`,
  `songkick`, `bandsintown`, `facebook`/`fb.com`, `lu.ma`/`luma`,
  `google`/`calendar.google`, `wikidata`, `ical`/`vcal`); otherwise
  the `IdentifierType` enum (`BookingNumber`, `ConfirmationCode`,
  `TicketNumber`, `EncounterId`, `TransactionId`, `ExternalRef`,
  `Tax`, `Other`) flows through as `Other(name)`
- Capacity caps (`maximum_attendee_capacity` /
  `maximum_physical_attendee_capacity` /
  `maximum_virtual_attendee_capacity`),
  `is_accessible_for_free`, and `super_event` (UUID → string) pass
  through unchanged
- **Language tags — known divergence (ET-8).** The service validates
  `in_language` entries as 2-letter ISO 639-1 codes (§6.5); the
  matcher documents its single `in_language` field as a full IETF
  BCP 47 tag. The adapter projects only the **first** `in_language`
  entry (trimmed; skipped when empty); any further entries are
  dropped. The projected value is **data-only** on the matcher side —
  no scoring component consults it — so the divergence is currently
  inert, and every ISO 639-1 code is a syntactically valid BCP 47
  tag. Revisit (and pin with a bridge test) if the matcher ever
  scores `in_language` or the service widens validation to full
  BCP 47

Service-only fields (`id`, `active`, `duration`, `time_zone`,
`all_day`, `image`, `same_as`, `disambiguating_description`,
`attendees`, `sponsors`, `funders`, `contributors`, `about`,
`works`, `sub_events`, `offers`, `links`, audit timestamps) are
dropped — they have no matcher counterpart. See
[`agents/matching.md`](../agents/matching.md) for the in-service
algorithm and the matcher crate's
[`spec.md §5–§7`](../../event-matcher-rust-crate/spec/index.md) for the
canonical algorithm.

### 6.3 Search

Tantivy across `name`, `alternate_names`, `description`, `keywords`,
`organizer_name`, `performer_name`, `identifier_value`, plus faceted
fields for `event_status`, `event_attendance_mode`, `event_type`,
`in_language`, location city / country / URL, and `start_date`
(yyyy-mm-dd for range queries). Full-text + fuzzy + boolean.
Pages by signed cursor (`limit` default 10, at most 500;
`Link: rel="next"` while hits follow; a bad `limit` or cursor is a
`422`). The response MUST say whether the index holds hits after the page
(`has_more`), since filters and deleted rows shorten pages. Results are ranked by relevance, not by time. Optional masking for events with
sensitive identifiers or party emails.

### 6.4 Duplicate detection and merging

- Real-time `409 Conflict` on `POST /api/events` when the blocking
  step (name + start-date) yields a candidate the matcher counts as a
  match (score ≥ `threshold_score`). Each candidate in the body carries
  its evidence. Since T-16 identical events with no shared identifier
  are caught too.
- Explicit `POST /api/events/check-duplicates`.
- **A proven pair is always flagged (AUD-M18).** A candidate whose
  evidence is `proven` is returned by `check-duplicates`, refuses a create
  with `409`, and is queued `pending` by the batch scan **whatever its
  score**: below the matcher's `threshold_score`, the check's bar, or the
  request's `threshold`. Its `is_match` and `score` are unchanged. Where a
  list is capped, proven candidates come first. A pair below the request's
  `threshold` is never merged or marked `AutoMerged`, whatever
  `auto_merge_threshold` is. `match` returns it when its score meets the
  caller's own `threshold`. Test: `tests/identifier_duplicates.rs`.
- Batch `POST /api/events/deduplicate`.
- Review queue (`Pending` / `Confirmed` / `Rejected` / `AutoMerged`),
  **persisted** since T-15 (2026-11-10) in the `review_queue` table
  (§10.1), as the family does
  ([match-search-merge.md](../../../agents/share/match-search-merge.md)).
  `POST /api/events/deduplicate` stores every pair it finds, in
  normalized order under a `UNIQUE` pair: a new pair is `pending`, and a
  re-scan refreshes the score and evidence of a stored pair but never
  its status, so a person's decision stands. The response returns the
  stored rows, whose ids are stable. `GET /api/events/review-queue`
  lists them newest first (`?status=`, `?limit=` default 100, at most
  500; a `limit` of `0` or above 500 is a `422`, not clamped; paged by
  signed cursor, `Link: rel="next"`), and
  `POST /api/events/review-queue/{id}/decision` with `{"status":
  "confirmed" | "rejected"}` decides a `pending` item, first writer
  wins in SQL (`404` unknown id, `422` already decided). A decision
  records the verdict only; merging stays `POST /api/events/merge`.
- **Automatic merge.** A still-`pending` pair whose score clears
  `auto_merge_threshold` **and** whose evidence is `proven`
  ([match-evidence.md](../../../agents/share/match-evidence.md) §4,
  `matching::permits_auto_merge`) is merged by the scan through the same
  path as `POST /api/events/merge` (`handlers::merge_by_id`: the same
  row locks, self-merge refusal, audit and outbox rows and index
  updates, both events read under the locks), into the **older** event (earlier
  `created_at`, then the lower id), and its row becomes `automerged`.
  `consistent` and `contradicted` pairs stay `pending` whatever their
  score. The merge scores the pair again from the two events as read
  under its locks, with the scan's matcher, value frequencies and
  thresholds, and writes nothing when they may no longer be merged
  automatically. A merge that fails (an event already merged away earlier
  in the scan, a pair no longer proven under the locks, a concurrent
  merge, a database error) leaves the row
  `pending`, is counted in the response's `auto_merge_failed`, and does
  not stop the scan.
- Merge picks the surviving record; transfers identifiers, alternate
  names, keywords, locations, parties, and `same_as` URLs; appends the
  duplicate's primary name as an `alternate_name` on the survivor;
  adds a `Replaces` link; soft-deletes the duplicate; returns a JSON
  snapshot (not stored, §10); emits a `Merged` event.

### 6.5 Validation and normalisation

`name` required; `start_date` required; `end_date ≥ start_date` when
both present; `door_time ≤ start_date`; `duration` parsed as ISO 8601;
`in_language` entries 2-letter ISO 639-1; `Online` attendance mode
expects a `Virtual` location; `Mixed` expects one physical + one
virtual; capacities non-negative and consistent; per-location checks
(place name, lat/lon range, URL scheme, address completeness);
per-offer checks (3-letter ISO 4217 currency, parseable price,
`valid_from ≤ valid_through`). Failed validation → `422`.

### 6.6 Privacy

Per-field masking of identifier values (often double as access tokens)
and party emails; external party IDs stripped from the masked view.
GDPR Article 15 export at `GET /api/events/{id}/export`. Consent
records (`Consent` model) let callers grant / revoke processing /
sharing / marketing / research consent per event. See
[`agents/share/privacy.md`](../../../agents/share/privacy.md).

### 6.7 Audit

Every CRUD / merge / link writes to `audit_log` with old + new JSON,
user ID, IP, user agent, timestamp.

### 6.8 FHIR R5

**Live.** A FHIR R5 `Appointment` surface is mounted at
`/fhir/Appointment{,/{id}}` — read / create / update / delete / search
— plus `GET /fhir/metadata` returning a `CapabilityStatement`, per the
family contract
[`agents/share/fhir.md`](../../../agents/share/fhir.md). Responses are
`application/fhir+json`; every non-2xx body is an `OperationOutcome`;
search returns a `searchset` Bundle. The schema.org/Event →
`Appointment` mapping is **best-effort** (`low` fidelity; gaps are
`TODO`-marked in `src/fhir/`); `Encounter` is a roadmap alternative.
`/fhir/*` sits behind the same blanket auth + ABAC guard as `/api/*`
when `EVENT_REQUIRE_AUTH` is on; `GET /fhir/metadata` is public.

### Duplicate candidates by identifier

Every event not deleted that holds one of the probe's identifier values MUST
be scored whatever its name or date (up to 1,000). Being compared does not
itself flag a pair: the matcher's score decides.

### Batch deduplication coverage (`tasks.md` AUD-M19)

A request takes up to `limit` active records (1 to 1,000, default 1,000) as
scan probes, in id order, and compares each with the next `max_candidates` of
them. Unless that compares every pair of active records, each probe MUST also
be compared with its blocked candidates anywhere in the registry (as
`check-duplicates`). The response MUST carry `next_after` while records are
left, which the request's `after` continues from (AUD-M22), so calling until
it is absent takes every record active throughout as a probe. A `limit` out of
range or an unknown `after` is a `422`. A `deduplicate` response MUST say how much was
covered: `all_records_scanned` (every active record was loaded as a scan
probe) and `all_pairs_compared` (every pair of active records was scored). A
run with either `false` does not show that the registry has no other
duplicates. No total is returned (`agents/share/restful.md`).
