# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [index.md](./index.md) (documentation map), [spec.md](./spec/index.md) (authoritative behaviour — each entry below corresponds to a section / FR / task in the spec), [README.md](./README.md) (user-facing overview).

## [Unreleased]

### Fixed — an unusable evidence bar could prove any pair (AUD-G3)

- A zero or negative `proof_bits` reported `Proven` for a pair with little or
  no evidence. Deserializing such a `MatchConfig` now fails, and one built in
  code never yields `Proven` (`agents/share/match-evidence.md`).

### Fixed — a test that only ever took one branch

- `phonetic_bonus_lifts_score_only_when_gate_clears` branched on the
  phonetic score, and its pair (Catherine/Kathryn, different Soundex)
  never cleared the gate, so the "bonus lifts the score" arm was never
  checked. It is now two tests, each asserting its own precondition:
  Smith/Smyth clears the gate and is lifted, Catherine/Kathryn does not.
- Tests for a blank id on the second side, the name+postcode rule without
  a name, every name algorithm, a missing phonetic score, a legacy
  `MatchResult` without `confidence`, distinct scheme labels, and the
  normaliser's non-ASCII and `00`-prefix paths. Lines 99.08% → 99.70%.

### Added — the demo binary is tested

- `tests/demo.rs` runs the demo and checks each example shows what its
  heading claims, so a library change cannot silently break or empty an
  example. The bin target is `test = false`: it has no unit tests, and its
  empty test harness was being counted as uncovered.
- The "Strict vs Lenient" example printed `Strict: 1.00 (match: false)`
  with no explanation. It now says strict mode also requires a
  deterministic match, which is why a near-perfect score is still a no.

### Added — correlated groups, value frequencies and per-term evidence (`agents/share/match-evidence.md` §6–§8)

- `CORRELATED_GROUPS`: `{coordinates, address}`, `{address, country_code}`,
  `{phone, email}`; overlapping groups merge,
  so coordinates/address/country code is one group. The strongest member
  counts in full and the rest at `CORRELATED_DISCOUNT = 0.5`
  (`group_bits`, `strongest_first`). Disagreements are discounted too.
- `name_phonetic_score` (Soundex) is no longer summed into the evidence
  at all: it is derived from the name, so it adds no term and is not
  counted in `fields_compared`. It still feeds `score` as a bonus. Only
  the opt-in `use_phonetic_matching` path is affected.
- `ValueFrequencies`, `NoFrequencies`, `FrequencyTable`, `MIN_SHARE`,
  `frequency_bits`, `FREQUENCY_COMPONENTS = ["name"]` and
  `frequency_key` (the matcher's normalised name). New
  `MatchingEngine::match_places_with_frequencies`; `match_places` calls
  it with `NoFrequencies`. Only an exact agreement on a shared normalised
  name is adjusted.
- `Evidence::components: Vec<ComponentBits>` (`#[serde(default)]`), every
  term including identifier and contradiction terms; they sum exactly to
  `weight_bits`.

### Behaviour change — evidence only

- `evidence.weight_bits` is lower where correlated components agree: a
  richly identical record goes from ≈ 55.3 to ≈ 44.4 bits (still
  `Proven`); two businesses in one building reach ≈ 15.3. `score`,
  `is_match`, `confidence` and the breakdown are unchanged.

### Added — match evidence beside the similarity score (`agents/share/match-evidence.md`)

- `src/evidence.rs`: Fellegi–Sunter log-likelihood evidence. `MatchResult`
  gains `#[serde(default)] evidence: Evidence` (`weight_bits`,
  `fields_compared`, `contradictions`, `strength`); `MatchConfig` gains
  `proof_bits` (default `30.0`). `Evidence`, `Contradiction` and
  `MatchStrength` are re-exported from the crate root. Missing components
  add `0` bits; a shared `PlaceId` adds `IDENTIFIER_BITS` (≈ 39.85) once;
  disjoint values under one scheme are a `Contradiction`
  (`identifier:<scheme>`). The name + postcode rule and `local_id` get no
  identifier bits. Per-component `m`/`u` table in spec §5.5.
- `score`, `is_match` and `confidence` are unchanged; every existing test
  passes as before. JSON written before the field still deserialises.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Added — score address `line2`/`county`/`country` as low-weight supporting fields (OQ-L, resolves OQ-G)

`Address.line2`/`county`/`country` were stored but never read by
`MatchingEngine::compare_addresses` (`src/matcher.rs`) — the address
score only ever consulted `postcode`/`city`/`line1`. Each of the three
now contributes a small **additive** sub-weight (line2 `0.1`, county
`0.1`, country `0.05`) in the existing weight-renormalised average,
only when populated on both sides; the original three fields' weights
(`0.5`/`0.3`/`0.2`) are unchanged, so an address comparison where none
of the three new fields is populated is byte-identical to before. Each
is guarded against a shared blank value scoring a spurious `1.0`
(`Scorer::jaro_winkler_similarity("", "")` is `1.0` by design) —
mirroring `local_id_score`'s "blank on both sides is not shared
identity" rule. Four new unit tests; `cargo test` (173 lib tests, up
from 169) + `cargo clippy --all-targets -- -D warnings` + `cargo doc
--no-deps` all clean. Closes OQ-G, removed from spec §10's open list.
See spec/10-open-questions.md OQ-L.

### Fixed — doc drift: stale MSRV 1.95/N-3 reference (2026-09-06)

`Cargo.toml` already declares `rust-version = "1.96"` (matching
`ci/msrv.txt` and the repository's current **N-2** policy), but the
`[0.7.0] — 2026-08-24` entry below still says `"1.95"` and "current stable minus
three" — the policy in effect when that entry was written, since
tightened. That entry is left as-written (a dated record of what was
true then); this entry is the correction, matching the pattern already
used elsewhere in the family (e.g. course-service T-29,
authentication-verifier AV-3, organization-matcher). No behaviour
change — `Cargo.toml`, `ci/msrv.txt`, and `scripts/ci-check.sh msrv`
already agreed on 1.96 before this change.

### Added

- **(spec/10-open-questions.md OQ-K, resolved — closes OQ-F) Opt-in
  `local_id` scoring.** `local_id` was unconditionally unscored — a
  correct default (different organisations may issue colliding
  values), but with no way for a caller who legitimately compares
  records from one known source to opt in. `MatchConfig` gains
  `score_local_id: bool` (default `false`, preserving prior behaviour
  byte-for-byte) and `local_id_weight: f64` (default `0.05`); when
  `score_local_id` is `true`, a new `local_id_score` component
  (exact-match after trim, `None` if either side's trimmed value is
  empty or absent — mirroring the empty-value guard already on
  `place_ids`/`PlaceId`) joins the weighted sum. Adding a fourth
  boolean config field tripped clippy pedantic's
  `struct_excessive_bools`; resolved with a narrow, documented
  `#[allow(clippy::struct_excessive_bools)]` on `MatchConfig` rather
  than changing the field's type. Four new unit tests in
  `src/matcher.rs`; `cargo test` (169 lib tests, up from 165) +
  `cargo clippy --all-targets -- -D warnings` + `cargo doc --no-deps`
  all clean. Spec §6 (new §6.7a) and §7 updated in the same change;
  `AGENTS.md`'s "do not score `local_id`" rule now states the opt-in.

### Security

- **(spec/10-open-questions.md OQ-I, resolved) Empty-value identity bypass
  on `PlaceId` via construction/deserialization.** `PlaceId::new` refuses
  an empty trimmed `value`, but `PlaceId` is not `#[non_exhaustive]` and
  both fields are `pub` with `#[derive(Deserialize)]`, so a struct literal
  or `serde_json` deserialization of untrusted input (`"value": ""`)
  bypassed that guard entirely. `shares_place_id` (`src/matcher.rs`) only
  checked emptiness on the outer `Vec`, not per entry, so two places each
  carrying one such empty-value id satisfied `id1 == id2` and spuriously
  tripped `deterministic_match` — the same false-identity class already
  closed for `name_and_postcode_match` (0.7.0, above) and for
  person-matcher's `passport_books_share_pair`, but never applied to this
  construction-bypass path. `shares_place_id` now skips any `PlaceId`
  whose trimmed `value` is empty on either side, matching the constructor's
  own definition of "empty". No weight/threshold or other behaviour change.

### Changed
- MSRV raised to Rust 1.96 (N-2 policy tightened from N-3; see spec/rust-msrv-n-minus-2/index.md).


### Added — `tags` weighted component (spec-first; implementation pending)

Spec added the **tags** match component
([spec §3.1 `tags` field + §3.1.1 row](./spec/03-data-model.md),
[§6.11 `tags_score`](./spec/06-per-field-scoring-algorithms.md),
[§7 `tags_weight` = 0.05](./spec/07-configuration.md), and
`MatchBreakdown::tags_score`). Tags are free-text operator labels scored
as a **supporting** set-Jaccard signal — identical in shape to how
`keywords` are scored where present. **Implementation is pending** — this
entry tracks the code follow-up:

- Add `tags: Vec<String>` to `Place` (default empty); add `tags(Vec<String>)`
  (replace) and `add_tag(impl Into<String>)` (append) to the `PlaceBuilder`.
- Implement `tags_score`: case-insensitively normalise (trim + ASCII
  lowercase) each side's tags into a set, dropping empty entries, then
  `|A ∩ B| / |A ∪ B|`; `None` when either side's set is empty (§6.11).
- Add `tags_weight` (default `0.05`) to `MatchConfig`; include `tags` in
  the renormalised weighted average; add `tags_score` to `MatchBreakdown`.
- Wire the service-side adapter (`to_matcher_place`) to route the service
  `tags` field (place-entity spec §5.3) + a bridge test.
- Unit tests for the Jaccard cases (disjoint, partial-overlap, identical,
  either-side-empty); `cargo test` +
  `cargo clippy --all-targets -- -D warnings` clean.

### Added — `setting` (indoor / outdoor) weighted component (spec-first; implementation pending)

Spec added the indoor/outdoor **setting** match component
([spec §3.1 field + `IndoorOutdoor` enum](./spec/03-data-model.md),
[§6.10 `setting_score`](./spec/06-per-field-scoring-algorithms.md),
[§7 `setting_weight` = 0.05](./spec/07-configuration.md), and
`MatchBreakdown::setting_score`). **Implementation is pending** — this entry
tracks the code follow-up:

- Add `setting: Option<IndoorOutdoor>` to `Place` and the `IndoorOutdoor`
  enum (`Indoor` / `Outdoor` / `Mixed`; `#[non_exhaustive]`); re-export from
  `lib.rs`; add to the `PlaceBuilder`.
- Implement `setting_score`: `1.0` equal, `0.5` Mixed-vs-(Indoor|Outdoor),
  `0.0` Indoor-vs-Outdoor, `None` when either side is absent (§6.10).
- Add `setting_weight` (default `0.05`) to `MatchConfig`; include `setting`
  in the renormalised weighted average; add `setting_score` to
  `MatchBreakdown`.
- Wire the service-side adapter (`to_matcher_place`) to route the service
  `setting` field (place-entity spec §5.3) + a bridge test.
- Unit tests for the four score cases; `cargo test` +
  `cargo clippy --all-targets -- -D warnings` clean.

## [0.7.1] - 2026-10-17

### Changed

- Dependency refresh within semver ranges (proptest 1.12). No API change.

## [0.7.0] — 2026-08-24

### Changed — coordinate fields named for their units (BREAKING)

- **`Place::latitude` / `Place::longitude` renamed to
  `latitude_as_decimal_degrees` / `longitude_as_decimal_degrees`**,
  across the Rust struct, the `PlaceBuilder` setters
  (`latitude`/`longitude` → `latitude_as_decimal_degrees`/
  `longitude_as_decimal_degrees`), and the serde JSON wire format —
  there is no serde alias for the old keys, so this is a breaking
  change for any caller constructing a `Place` by struct literal
  (blocked by `#[non_exhaustive]`), calling the old builder methods, or
  deserialising JSON that used the old field names. `altitude`/
  `elevation` were already named `altitude_as_metre`/`elevation_as_metre`
  and are unchanged.
- The companion to storing coordinates as exact decimals (0.6.0): that
  change made the values exact; this one makes the names say what they
  are, so a reader cannot mistake degrees for radians without opening
  the spec.
- `spec/03-data-model.md` §3.1 updated to match (struct listing and
  field table).
- Version bumped `0.6.1` → `0.7.0` under semver: a public field rename
  is breaking.

### Added — declared MSRV (Rust 1.95)

- `Cargo.toml` now declares `rust-version = "1.95"`, the repository's
  **current stable minus three** floor
  (`spec/rust-msrv-n-minus-3/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.95 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption.

### Added — cargo-fuzz harness (SEC-I2)

- A `fuzz/` [`cargo-fuzz`](https://rust-fuzz.github.io/book/) crate with
  three coverage-guided libFuzzer targets, adopting the person-matcher
  reference scaffolding: `match_places` (deserialize a JSON `[place_a, place_b]`
  tuple → `MatchingEngine::match_places`; finite score in `[0,1]`, both orders),
  `normalizer` (the pure `Normalizer` helpers — name / postcode / phone / E.164 / address / phonetic / email — over arbitrary
  UTF-8, never-panic), and `scorer` (the pure `Scorer` similarities;
  finite in `[0,1]`). Run on nightly: `cargo +nightly fuzz run <target>`
  (see `fuzz/README.md`). The `fuzz/` crate is standalone (not a workspace
  member), so it never affects the crate’s normal stable build/test/clippy.
  Verified: `cargo +nightly fuzz build` compiles all three targets and
  short time-boxed campaigns run clean (millions of execs, no panics).

### Security

- **SEC-M2 (High): empty-normalisation guard on the `name` + `postcode`
  deterministic short-circuit.** The `name_and_postcode_match` rule
  (`src/matcher.rs`) compared normalised name and postcode with no
  post-normalisation empty check, so two unrelated places whose name and
  postcode both normalise to the empty string (e.g. `name="."`,
  `postcode=" "`) satisfied `"" == ""` twice and short-circuited to a
  spurious `1.0` identity match. The rule now returns `false` when either
  the normalised name OR the normalised postcode is empty — a value that
  normalises to empty is not identity evidence. Same bug class as the
  person-matcher `passport_books_share_pair` fix. No weight/threshold or
  other behaviour change.

### Fixed

- Formatting drift in `src/matcher.rs` (one test's builder chain was not
  rustfmt-formatted); `cargo fmt --check` is clean again. No behaviour
  change.

## [0.6.1] — 2026-06-15

### Changed — documentation harmonisation pass

- Removed cross-domain residue inherited from the prior person/worker
  matcher domain. The `src/normalizer.rs` module doc and the
  `COUNTRY_PHONE_TABLE` doc comments no longer describe places as having
  "demographics" or justify the phone-country coverage by "national
  healthcare identifier"; they now match the spec §4.3.2 framing of the
  supported countries as place-data-source jurisdictions. The email
  normaliser doc no longer references "healthcare data".
- Corrected the `PlaceCategory` variant count in `agents/testing.md`
  (35 unit variants + `Other` = 36 total) and reworded the adapter
  builder-surface description to the actual `Place` builder (name /
  alternate_names, coordinates, category, place_ids, address, phone /
  email, geographic fields) rather than person-domain "demographic /
  identifier" slots. Flagged the `se_personnummer` precedent anecdote as
  cross-crate history, not `place-matcher` behaviour.
- Updated the `place-matcher = "0.4"` dependency snippet in `README.md` /
  `index.md` to `"0.6"` to match the published-target version.
- Rewrote `CHANGELOG.md`: removed a duplicate `[Unreleased]` block that
  was verbatim person/worker-matcher history (national identifiers, blood
  type, passports, birth/death dates, DOB heuristic, middle name,
  nicknames, removed `identifiers.rs` / `nicknames.rs`) describing
  features that do not exist in the place-matcher and citing nonexistent
  spec sections.

### Added — tests

- New `#[test]` cases in `src/matcher.rs` pinning previously
  doctest-only / untested behaviour: `Confidence::from_score` degenerate
  inputs (NaN / negative → Low, `> 1.0` → High); the address line-1
  house-number blend (`0.6 × street + 0.4 × house-number-equality`, with
  street-only fallback when a house number is absent on either side);
  cross-country phone disambiguation (same NSN, UK vs FR, must not
  collide) and the E.164-preferred / legacy-fallback path;
  engine-level email scoring (`None` when unparseable vs `0.0` when both
  parse but differ); and the phonetic bonus gate (`> 0.9` firing lifts
  the renormalised score vs not firing).

No functional change to the library API.

## [0.6.0]

### Changed — `chrono` eliminated

- `chrono` (an unused manifest dependency flagged for removal) is gone;
  `place-matcher` carries no date dependency. See the Dependencies note
  below. No functional change.

### Added — adapter-contract test (CI guardrail for the public API)

- New `tests/adapter_contract.rs` (12 tests). Pins every public
  symbol downstream service adapters depend on: builder methods,
  `MatchingEngine::default_config` / `::new` / `match_*` /
  `deterministic_match` / `match_one_to_many`, `MatchResult` field
  shape (`score`, `is_match`, `confidence`, `breakdown`), the
  `MatchBreakdown` per-component fields the adapter inspects,
  `MatchConfig::strict` / `::default` / `::lenient` forming a
  monotonic threshold ladder, `Confidence::{High, Medium, Low}`,
  and `MatchResult` JSON round-trip.
- A rename or removal of any of the above breaks this test, failing
  the matcher's own CI **before** publish — making cross-crate
  breakage deliberate.

**Migration note.** 0.4.0 was the first release of `place-matcher` as a geographic place-matcher library. Prior 0.3.x releases targeted a different domain entirely. There is **no smooth upgrade path** from 0.3.x to the 0.4.x+ place-matcher line — every public type has different fields, every scoring component has different semantics, and the `MatchConfig` weight table has been replaced. Downstream code must be rewritten against the new surface; treat the upgrade as an integration project, not a version bump.

### Place model (current shape)

- `Place` fields: `name`, `alternate_names`, `latitude`, `longitude`, `category`, `place_ids`, `address`, `phone`, `email`, `local_id`, `altitude_as_metre`, `elevation_as_metre`, `area_as_metre_2`, `country_code_as_iso_3166_1_alpha_2`, `maximum_capacity_count`.
- `Place` is `#[non_exhaustive]`; construct via `Place::builder()`. The builder accepts `impl Into<String>` on every string setter.
- `Place::validate` requires only that `name` is set; otherwise returns `MatchingError::MissingField`.

### Address model

- `Address` fields: `line1`, `line2`, `city`, `county`, `postcode`, `country`. All `Option<String>`. `#[non_exhaustive]`. Fluent `with_*` setters.

### MatchBreakdown

- Fields: `name_score`, `name_phonetic_score`, `coordinates_score`, `address_score`, `category_score`, `country_code_score`, `place_ids_score`, `phone_score`, `email_score`. Each is `Option<f64>` in `[0.0, 1.0]`; `None` means the field did not participate.

### MatchConfig — weight table

- `name_weight` = `0.20`
- `coordinates_weight` = `0.30`, with `coordinates_scale_metres` = `50.0`
- `address_weight` = `0.10`
- `category_weight` = `0.10`
- `country_code_weight` = `0.05`
- `place_ids_weight` = `0.15`
- `phone_weight` = `0.03`
- `email_weight` = `0.02`
- Thresholds: default `0.80`, strict `0.95`, lenient `0.65`.
- `use_phonetic_matching` defaults to `false`; lenient preset turns it on. When on and the gating phonetic score exceeds `0.9`, a `0.05`-weighted bonus is added (never lowers the score).
- `phone_default_country` retained (defaults to `Some("GB")`).
- `gmail_dot_folding` retained (defaults to `false`).
- `strict_mode` retained; when true, `is_match` additionally requires `deterministic_match`.

### Deterministic match

- Any shared `(scheme, value)` pair in `place_ids`, OR identical normalised `name` plus identical normalised `address.postcode`.

### Added — geographic primitives and types

- `PlaceCategory` enum — coarse-grained category (Hotel, Restaurant, Cafe, Bar, Shop, Mall, Hospital, School, University, Library, Museum, Theatre, Cinema, Park, Beach, Stadium, Airport, RailwayStation, BusStation, Bank, PostOffice, Government, Monument, ReligiousBuilding, Cemetery, Mountain, Lake, River, City, Town, Village, Neighborhood, OfficeBuilding, Residence, Warehouse, plus `Other(String)`). `#[non_exhaustive]`.
- `PlaceId { scheme: PlaceIdScheme, value: String }` and `PlaceIdScheme` enum (Google, OsmNode, OsmWay, OsmRelation, GeoNames, Wikidata, Foursquare, Here, Mapbox, Other(String)). `#[non_exhaustive]`. `PlaceId::new` trims and rejects empty values.
- Geographic primitives on `Scorer`:
  - `Scorer::haversine_metres(lat1, lon1, lat2, lon2)` — great-circle distance in metres using Earth radius `6_371_000` m. Total over `f64`; handles equator and date-line crossings.
  - `Scorer::coordinates_score(distance_metres, scale_metres)` — Gaussian decay `exp(-(d/s)^2)` clamped to `[0.0, 1.0]`. Non-finite / non-positive scale / negative distance yields `0.0`.
- Geographic fields on `Place`: `latitude`, `longitude`, `altitude_as_metre`, `elevation_as_metre`, `area_as_metre_2`, `country_code_as_iso_3166_1_alpha_2`, `maximum_capacity_count`.
- `name + alternate_names` best-of cartesian product name scoring.
- `MatchingError` (`#[non_exhaustive]`, single variant `MissingField`) returned by `Place::validate` against the `name` requirement.

### Dependencies

- Retained: `serde`, `serde_json`, `unicode-normalization`, `strsim`, `thiserror`, `soundex`.

---

Earlier history (pre-0.4.0, including the prior non-place domain) is not
applicable to the geographic place-matcher and is intentionally omitted.
