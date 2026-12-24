## 6. Functional Requirements

### 6.1 Identity management

- Create / read / update / soft-delete person records.
- Multiple identifiers (typed, system-qualified).
- Identity documents with expiry tracking.
- Multiple addresses, telecom, emergency contacts.
- Automatic event publish on every CRUD. See
  [`agents/share/auditability.md`](../../../agents/share/auditability.md).

### 6.2 Matching

Algorithm reference: [`agents/matching.md`](../agents/matching.md).

| Strategy | Output | Use |
|---|---|---|
| Probabilistic | Weighted sum 0.00–1.00 | Fuzzy input |
| Deterministic | Rule-based; short-circuits on tax-ID, identifier, or document exact match | Hard guarantees |

Default component weights:

| Component | Weight | Algorithm |
|---|---:|---|
| Name | 0.30 | Jaro-Winkler + Levenshtein + Soundex bonus |
| Birth date | 0.25 | Date proximity |
| Gender | 0.10 | Exact / unknown handling |
| Address | 0.10 | Weighted postal / city / state / street |
| Identifier | 0.10 | Type + system + value match |
| Tax ID | 0.10 | Exact match (deterministic short-circuit to 1.0) |
| Document | 0.05 | Type + number match |

Match quality (configurable thresholds):

| Quality | Score |
|---|---|
| Definite | ≥ 0.95 |
| Probable | ≥ 0.85 |
| Possible | ≥ 0.50 |
| Unlikely | < 0.50 |

#### Interoperability with `person-matcher`

The service embeds the sibling `person-matcher` crate (path dependency
declared in `Cargo.toml`) and re-exports it from
`src/matching/mod.rs` as `matcher_lib`. The matcher crate is the
**canonical reference algorithm** — it carries 40+ national-identifier
parsers (UK NHS, FR NIR, US SSN, BR CPF, IN Aadhaar, …), passport-book
matching, blood-type signals, nickname tables, and three tuned config
presets (`strict` / `default` / `lenient`) that the in-service matcher
does not duplicate.

Bridge: [`src/matching/adapter.rs`](../src/matching/adapter.rs) exposes
`to_matcher_person(&service::Person) -> person_matcher::Person`. The
projection lifts the service's FHIR-shaped record (named `HumanName`,
`Vec<Identifier>` with FHIR system URIs, `Vec<Address>`,
`Vec<ContactPoint>`, `Vec<IdentityDocument>`) into the matcher's flat
builder shape:

- `name.family` → `family_name`; first/second `name.given` → `given_name` / `middle_name`
- `birth_date` → `date_of_birth`; `gender` → `gender`
- First `addresses[]` → `address` (rest → `previous_addresses`); `state` renamed `county`, `postal_code` → `postcode`
- First telecom of each `ContactPointSystem` → `phone` / `mobile` / `email`
- `identifiers[]` routed to country-specific slots by `system` URI (e.g. `https://fhir.nhs.uk/Id/nhs-number` → `uk_nhs_number`); falls back to `IdentifierType` when no URI hint
- `tax_id` defaults to `us_ssn` unless a typed identifier overrides
- `IdentityDocument` of type `Passport` → `passport_books` (one per passport)

Registry-only fields (`id`, `active`, `deceased_datetime`,
`managing_organization`, `links`, `created_at`, …) are dropped — they
have no matcher counterpart. The projection is **lossy by design** so
callers can use the reference algorithm without rewriting their
domain model. See [`agents/matching.md`](../agents/matching.md) for the
in-service algorithm and the matcher crate's
[`spec.md §12`](../../person-matcher-rust-crate/spec/index.md) for the
canonical algorithm.

### 6.3 Search

Powered by Tantivy across 11 indexed fields. Full-text + fuzzy +
phonetic, boolean syntax, signed cursor pagination (`limit` + `cursor` +
`Link: rel="next"`, `MAX_LIMIT = 500`, `agents/share/restful.md`), optional
sensitive-field masking. Index stays synchronised with database writes;
bulk re-index supported.

### 6.4 Duplicate detection and merging

- Real-time `409 Conflict` on `POST /api/persons` when matches exceed
  the configured threshold.
- Explicit `POST /api/persons/check-duplicates`.
- Batch `POST /api/persons/deduplicate` with configurable `threshold`,
  `max_candidates`, `auto_merge_threshold`.
- Review queue with `Pending` / `Confirmed` / `Rejected` / `AutoMerged`.
- **Match evidence** ([match-evidence.md](../../../agents/share/match-evidence.md),
  §10 step 4; T-41). Every scored pair — the `match` endpoint,
  `check-duplicates`, the create-time `409` body, the batch scan and its
  stored review items, bulk-import review rows — carries the matcher's
  `evidence` (weight in bits, fields compared, contradictions, strength,
  per-term listing) beside the service's own renormalised `score`, which
  is unchanged and still ranks and filters. Evidence is computed through
  `matching::adapter::to_matcher_person` and the canonical engine's
  `match_persons_with_frequencies` (default `MatchConfig`: `is_match` at
  `0.85`, proof bar `30` bits). It holds component names and bits, never
  a field value.
- **Auto-merge only on `proven`.** The batch scan flags a pair
  `AutoMerged` only when `score >= auto_merge_threshold` **and**
  `evidence.strength == proven`; a `consistent` pair (name + birth date +
  gender only: twins) or a `contradicted` one (two different national
  identifiers under one scheme) is queued `Pending` whatever its score.
  The service performs no automatic merge itself; the flag is the only
  auto-merge surface, and the gate is `matching::evidence::auto_merge_permitted`.
  The create-time `409` is unchanged.
- **Value frequencies** (match-evidence.md §7). The batch scan counts
  given name, family name and birth date (the matcher's
  `FREQUENCY_COMPONENTS`, keyed by its `frequency_key`) over the records
  it loaded. The interactive paths use a table cached in app state,
  built by a keyset scan of active persons (`db::frequency`, 1 000 per
  page, capped at 200 000: above the cap the table is a sample of the
  first 200 000 by id) and rebuilt on a spawned task when older than ten
  minutes; a request never waits on it, and before the first build it
  uses no frequencies. Below `MIN_FREQUENCY_POPULATION` (1 000) records
  no table is supplied, because a share from a small population is
  noise.
- Merge transfers identifiers, names, addresses, contacts, documents,
  tax ID, emergency contacts; appends the duplicate's primary name as
  a "former" alias on the survivor; adds `Replaces` link; soft-deletes
  the duplicate; records a JSON snapshot; emits a `Merged` event.
- A merge MUST lock both rows, in id order, before it reads them, and
  decide on and fold what it reads under the lock, so an edit committed
  while it waited is kept (UPD-3). A record that is not live then is
  `404`. The survivor, the duplicate's soft delete, the merge links
  between the two and the audit rows commit in one transaction. The merge
  history is those links and audit rows; there is no table for it.
- An update or a soft delete applies only to a live row, read under its
  lock. One that waited for another delete or an erasure is `404` and
  changes nothing, on REST, FHIR and (for a delete, as gRPC has no update)
  gRPC.
- The merge response shows the survivor as `GET /api/persons/{id}` shows it
  to the caller: masked under a `mask` obligation, and `null` where the
  policy denies the read. `transferred_data` is `null` unless the caller
  may read both records unmasked (UPD-6).

### 6.5 Validation and normalisation

Required `family` + first `given` name; future-date guard on birth date;
tax-ID format; email regex; phone digit count; address completeness;
document number required + expiry guard; emergency-contact name +
relationship required. Phone normalised E.164-like; addresses
standardised. Failed validation → `422`.

### 6.6 Privacy

Per-field masking, GDPR Article 15 export at
`GET /api/persons/{id}/export`, masked view at
`GET /api/persons/{id}/masked`, consent model with type + status +
dates, `has_active_consent()` utility. Masking keeps the last four
**characters** of each redacted value visible and replaces preceding
alphanumeric characters with `*` (non-alphanumeric separators pass
through); it counts Unicode scalar values, not bytes, so multibyte
input (accented names, non-Latin identifiers) is masked without
panicking. See
[`agents/share/privacy.md`](../../../agents/share/privacy.md).

With `PERSON_REQUIRE_AUTH` on, the export, the masked view, merge and
erasure take the record-level decision on the stored person and answer
`403` where the policy denies it, as `GET /api/persons/{id}` does. The
export returns the person masked under a `mask` obligation, and the masked
view also hides any field group an obligation names. Merge is decided as
`destructive` on **both** records. Erasure is decided as `DELETE` is, on
the stored row even when it is soft-deleted; an id with no stored row has
nothing to decide on, so it needs the `destructive` permission.

With `PERSON_REQUIRE_AUTH` on, a caller from whom any part of the stored person is
masked MUST NOT replace it (UPD-2): sending the masked view back would store
the redacted values over the real ones. `PUT` on REST and FHIR, and an import row
that would replace the person, answer `403` (a `forbidden` error row for the import) when a `mask` obligation on the write
or on the read hides a field group the replacement writes, which is every
group of the record itself. A group the record does not hold hides nothing
in it and does not refuse. The write decision and this one are taken on
the row the write has locked. Deletes, links and merges are not affected.

Erasure also reaches the copies of the record in this service (UPD-4), in
its own transaction and for an id with no stored row too:

- `event_outbox`: published rows about the record are deleted. A row still
  to ship keeps its identifiers and edge references, with the tombstone
  name for the person's name and no link `role`.
- The `role` on its cross-service links, those links' audit rows and
  the review queue's evidence about it are cleared. The pair, its score and
  its decision stay.
- Creating or withdrawing a cross-service link MUST lock the person's live
  row first. A person deleted or erased by then is `404`, with no edge, event
  or audit row written. So is an edge already withdrawn, which keeps the time
  it was withdrawn.
- After the commit, the events buffered in memory lose the record's data.
  Each process clears only its own buffer. An event is published after its
  write commits, so one whose write commits just before the erasure can
  still enter the buffer after it was cleared.
- An erasure MUST be announced, or the link graph keeps the person's edges:
  an `unlinked` event for each edge it withdraws, then a `deleted` one if
  the person was live. They carry the tombstone name and no `role`. Under
  the `outbox` transport they are rows written in the erasure's transaction,
  after the clearing above, so they are not cleared with it. Under
  `memory` they are published after the commit. An erasure repeated has
  nothing left to announce.
- A record connected to it by merges, at any distance, may hold data copied
  from it. Erasure MUST NOT cascade to those: each is a record in its own
  right. The response names every one not erased in `also_held_by`, and the
  `erased` audit row records how many. **The erasure is complete only when
  the caller has erased each of them.** The merge links stay, holding
  record ids only, so a later erasure can still find them.

The retention sweep erases the same way. It reports nothing about merged
records and erases each only when its own rule is met.

### 6.7 Audit

Every CRUD / merge / link writes to `audit_log` with old + new JSON,
user ID, IP, user agent, timestamp. Queries: per-person, recent
system-wide, per-user. See
[`agents/share/auditability.md`](../../../agents/share/auditability.md).

The audit row of a create, update, delete, merge or link write MUST commit
in the write's own transaction, under either event transport. A write whose
audit row fails is rolled back, and an erasure that waited for the write
redacts the row with the rest.

With `PERSON_REQUIRE_AUTH` on, the per-person trail takes the same decision
as reading the person, on the stored row so that it outlives a soft delete,
and any `mask` obligation withholds `old_values` and `new_values`. The
recent and per-user lists span every record, so they need the
`destructive` permission; so does the trail of an id with no stored row.
The accounting of disclosures (`/audit/disclosures`) follows the same rule
as the per-person trail, so it too answers for a deleted or erased person
(UPD-6).

### 6.8 FHIR R5

Bidirectional Person resource conversion under `/fhir/Person`. Search
parameters: `name`, `family`, `given`, `identifier`, `birthdate`,
`gender`, `_count`. OperationOutcome on error.

### Duplicate candidates by identifier

Every person not deleted that holds one of the probe's tax ID, identifier
values or document numbers, in any of those three places, MUST be scored
whatever its name (up to 1,000). Values are compared ignoring case and all
but ASCII letters and digits. Being compared does not itself flag a pair: the
scorer decides.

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
