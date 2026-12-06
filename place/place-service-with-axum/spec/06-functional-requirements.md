## 6. Functional Requirements

### 6.1 Identity management

- Create / read / update / soft-delete place records.
- Multiple identifiers per place.
- Hierarchy management via `contained_in_place` / `contains_place`.
- Multiple amenity features and opening-hours specifications.
- Automatic event publish on every CRUD.

### 6.2 Matching

Algorithm reference: [`agents/matching.md`](../agents/matching.md).

Default component weights (sum to 1.0):

| Component | Weight | Algorithm |
|---|---:|---|
| Name | 0.35 | Jaro-Winkler + Soundex phonetic bonus |
| Geo coordinates | 0.25 | Haversine distance with sigmoid decay |
| Address | 0.20 | Weighted postal / locality / street / region / country |
| Place type | 0.10 | Exact match |
| Identifier | 0.10 | Type + value exact |

Deterministic short-circuit: exact GLN match → 1.0.

Match quality (configurable thresholds):

| Quality | Score |
|---|---|
| Certain | ≥ 0.95 |
| Probable | ≥ 0.80 |
| Possible | ≥ 0.60 |
| Unlikely | < 0.60 |

#### Interoperability with `place-matcher`

The service embeds the sibling `place-matcher` crate (registry
dependency `place-matcher = "0.6.1"` in `Cargo.toml`) and re-exports it from
`src/matching/mod.rs` as `matcher_lib`. The matcher crate is the
**canonical reference algorithm** — it carries the full
`PlaceCategory` vocabulary (34 variants), `PlaceIdScheme` for
external IDs (Google, OSM nodes/ways/relations, GeoNames, Wikidata,
Foursquare, Here, Mapbox, …), Haversine + Gaussian-decay geo scoring,
weight renormalisation for missing fields, and three tuned config
presets (`strict` / `default` / `lenient`) that the in-service
matcher does not duplicate.

Bridge: [`src/matching/adapter.rs`](../src/matching/adapter.rs) exposes
`to_matcher_place(&service::Place) -> place_matcher::Place`. The
projection lifts the service's schema.org-shaped record (`PostalAddress`,
`GeoCoordinates`, `PlaceType`, `Vec<PlaceIdentifier>`) into the
matcher's flat builder shape:

- `name` → `name`; `alternate_name` (Option) → first entry of `alternate_names`
- `place_type` → `category` (12-variant service enum → 34-variant matcher vocabulary, with `Other(s)` flowing through)
- `address.street_address` → `line1`; `address_locality` → `city`; `address_region` → `county`; `postal_code` → `postcode`; `address_country` → `country` (and `country_code_as_iso_3166_1_alpha_2` if 2-character)
- `geo.latitude` / `.longitude` / `.elevation` → bare `f64` slots + `elevation_as_metre`
  (converted from the stored exact decimals at this boundary; Haversine is
  floating-point — see spec §5.2.1)
- `telephone` → `phone`
- `global_location_number` → `add_place_id(Other("GLN"), value)`
- `branch_code` → `add_place_id(Other("BranchCode"), value)`
- `identifiers[]` routed to `PlaceIdScheme` via `map_identifier_scheme` (`OpenStreetMap` → `OsmNode`; `Fips` / `Gnis` / `Custom(s)` → `Other(name)`)
- `maximum_attendee_capacity` → `maximum_capacity_count`

Registry-only fields (`id`, `is_deleted`, `created_at`, `keywords`,
`amenity_features`, `opening_hours`, `description`, `fax_number`,
`url`, `public_access`, `smoking_allowed`, …) are dropped — they
have no matcher counterpart. See
[`agents/matching.md`](../agents/matching.md) for the in-service
algorithm and the matcher crate's
[`spec.md §5–§7`](../../place-matcher-rust-crate/spec/index.md) for the
canonical algorithm.

#### 6.2.1 Match evidence

Beside its own score, every scored pair carries the place-matcher's
**evidence** ([`agents/share/match-evidence.md`](../../../agents/share/match-evidence.md)):
`weight_bits`, `fields_compared`, `contradictions`, `strength`
(`proven` / `consistent` / `contradicted` / `non_match`) and the
per-term `components`. `PlaceMatcher::evaluate` computes it through
`adapter::to_matcher_place` with an engine whose `match_threshold` is the
service's `MATCHING_THRESHOLD`, so the matcher's `consistent` line sits at
the score the service uses. The service keeps its own `score` for
ranking, thresholds and `409`s; evidence decides only auto-merge (§6.4).

Evidence holds component names and bits, never field values. The one
caller-supplied string it can carry is the **scheme** label of a custom
identifier type in a contradiction (`identifier:other:<scheme>`), which is
a type name, not a value. It is therefore returned unchanged on masked
paths.

**Value frequencies** (match-evidence §7). The matcher's frequency
component is `name`: agreeing on a chain name proves less than agreeing
on a rare one. `matching::frequency` counts, over active places mapped
through the adapter and keyed by the matcher's `frequency_key`, the share
of records holding each name (a record holding a value under both its
names counts once), and the service passes it to
`match_places_with_frequencies`. Only `evidence` changes.

- `MIN_FREQUENCY_POPULATION` = 1 000: below it the source is
  `NoFrequencies` and the plain `u` table applies, because a share from a
  small population is noise.
- Batch `deduplicate` counts over the records the scan loaded.
- Create-time and `check-duplicates` read `FrequencyCache` in app state.
  It is rebuilt **lazily in the background**: a request that finds it
  missing or older than ten minutes starts one rebuild (at most one at a
  time) and uses the table it has, so no request ever waits on a scan;
  the first requests after boot use `NoFrequencies`. A rebuild pages
  active names by `id` (`db::active_names_page`, 1 000 a page) and stops
  at `FREQUENCY_SCAN_CAP` = 200 000 records: above that the table is a
  sample of the first 200 000 ids (random UUIDs, so effectively random).
  A failed rebuild logs a warning and keeps the old table.

### 6.3 Search

Tantivy across `name`, `alternate_name`, `identifiers`, address
components, `place_type`. Full-text + fuzzy + boolean. Search query
parameters: `q`, `limit`, `cursor`, `fuzzy`, `mask_sensitive`. Paging
is by signed cursor (`agents/share/restful.md`, §9): `?limit=` and a signed `?cursor=`, a `Link: rel="next"` header while more rows follow, no total, and a `422` `invalid_page` on a bad limit or cursor.

**Geo-radius search** (`GET /api/places/nearby?lat=&lon=&radius_km=
&limit=&cursor=`, §13 T-9, delivered) filters places within
`radius_km` of `(lat, lon)`, nearest-first and then by `id`, and pages
the same way. [`search_box`](../src/matching/geo.rs) computes a coarse
rectangular pre-filter on the same 6 371 km sphere the Haversine
distance uses, wrapping across the antimeridian (`west > east`) and
covering every longitude once the circle reaches a pole.
`db::PlaceRepository::page_within_radius` runs it over `idx_places_geo`
and computes the Haversine distance in SQL, which filters to the
circle, orders and pages, so following `next` reaches every place in
the radius however many share the box (§13 T-21). The cost is a sort
of every place in the box on each page; the request limits in
`agents/share/security.md` §4 bound how often a caller can ask.
PostGIS-backed spatial indexing is a further roadmap item (§13 T-1) —
this SQL-range pre-filter is the interim answer the extensions list
(§10.2) already named.

### 6.4 Duplicate detection and merging

- Real-time `409 Conflict` on `POST /api/places` when an existing
  place is within proximity threshold + name match.
- Explicit `POST /api/places/check-duplicates`.
- Batch `POST /api/places/deduplicate`, scanning `max_candidates` active
  records (default 100, at most 1 000; above is a `422`) and scoring
  every pair.
- Review queue (`Pending` / `Confirmed` / `Rejected` / `AutoMerged`).
  A scanned pair is marked `automerged` only when its score is at least
  `auto_merge_threshold` (request field, default 0.95) **and** its
  evidence strength is `proven` (§6.2.1, match-evidence §4). A
  `consistent` pair (agreeing on what both hold, proving too little,
  such as a name alone) and a `contradicted` pair (conflicting
  identifiers under one scheme) stay `pending` at any score. The mark is
  only a mark: this service executes no merge without an operator. The
  create-time `409` is unchanged.
- Merge transfers identifiers, alternate names, amenity features,
  opening-hours specifications, `same_as` URLs, hierarchy links;
  appends the duplicate's name as `alternate_name` on the survivor;
  adds a `Replaces` link; soft-deletes the duplicate; records a JSON
  snapshot; emits a `Merged` event.

### 6.5 Validation and normalisation

Required `name`; coordinate bounds; GLN check digit; URL protocol;
telephone format; opening-hours times (24-hour `HH:MM`); address
completeness; place hierarchy acyclicity.
Address normalised (title-case locality, uppercase region / country,
expand St. / Ave. / Rd. abbreviations). Coordinate normalisation
(decimal degrees, WGS 84). Failed validation → `422`.

### 6.6 Privacy

Per-field masking for sensitive contact fields: phone, fax, exact
coordinates rounded to 2 decimal places (~1 km precision). GDPR
Article 15 export at `GET /api/places/{id}/export`. Consent model
where the place represents a private residence.

### 6.7 Audit

Every CRUD / merge / link writes to `audit_log` with old + new JSON,
user ID, IP, user agent, timestamp.

### Batch deduplication coverage (`tasks.md` AUD-M19)

A request takes up to `max_candidates` records (1 to 1,000, default 100) as
scan probes, newest first, and compares every pair of them. When the
registry holds more, each probe MUST also be compared with its blocked
candidates anywhere in the registry (as `check-duplicates`), and the response
MUST carry `next_after` while records are left, which the request's `after`
continues from (AUD-M22). Calling until `next_after` is absent takes every
record active throughout as a probe. A `max_candidates` out of range or an
unknown `after` is a `422`. A `deduplicate` response MUST say how much was
covered: `all_records_scanned` (every active record was loaded as a scan
probe) and `all_pairs_compared` (every pair of active records was scored). A
run with either `false` does not show that the registry has no other
duplicates. No total is returned (`agents/share/restful.md`).
