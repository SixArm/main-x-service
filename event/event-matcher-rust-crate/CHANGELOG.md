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

### Fixed — a timezone offset is range-checked

- `Normalizer::parse_iso8601_unix_seconds` accepted any two-digit offset,
  so `+99:99` parsed as a 99-hour, 99-minute shift and moved the instant.
  It now refuses an offset hour outside `0..=23` or minute outside
  `0..=59` (RFC 3339 `time-numoffset`), and the date field is then treated
  as missing, as for any other malformed date (spec §4.7).
- Unit tests for the parser's accepted shapes, with expected values
  computed outside the crate, and for each refused shape; the doctests
  that already showed some of these do not count toward coverage.

### Added — the demo binary is tested

- `tests/demo.rs` runs the demo and checks each example shows what its
  heading claims, so a library change cannot silently break or empty an
  example. The bin target is `test = false`: it has no unit tests, and its
  empty test harness was being counted as uncovered.
- The "Strict vs Lenient" example printed `Strict: 1.00 (match: false)`
  with no explanation. It now says strict mode also requires a
  deterministic match, which is why a near-perfect score is still a no.

### Added — match evidence (T-6, 2026-11-09)

- `MatchResult::evidence: Evidence` (`#[serde(default)]`): Fellegi–Sunter
  log-likelihood `weight_bits`, `fields_compared`, `contradictions`, and a
  `MatchStrength` verdict (`Contradicted` / `Proven` / `Consistent` /
  `NonMatch`), per the family contract `agents/share/match-evidence.md`.
  New module `evidence` with this crate's per-component `m`/`u` table;
  `Evidence`, `Contradiction`, `MatchStrength` re-exported from the root.
- `MatchConfig::proof_bits` (default `30.0`): the bar for `Proven`.
- A shared `event_ids` value adds identifier bits once; disjoint values
  under the same scheme on both sides are a contradiction
  (`identifier:<scheme>`). Identical name + start date alone is
  `Consistent`, not `Proven`. Spec §5.5, §7.1, §9.2; T-6.
- `score`, `is_match` and `confidence` are unchanged.

### Added — correlated groups, value frequencies, per-term evidence (T-7, 2026-11-09)

- Correlated components (contract §6): `evidence::CORRELATED_GROUPS` =
  `{start_date, end_date}`, `{location, organizer, country_code}`,
  `{url, name}`; the strongest present member counts in full and the
  rest at `CORRELATED_DISCOUNT = 0.5` (`group_bits`, `strongest_first`).
  Two occurrences of one series a week apart are no longer `Proven`
  (26.17 bits, was 32.95). The richest identical record without an
  identifier drops from 67.92 to 56.58 bits and stays `Proven`.
- Value frequencies (contract §7): `ValueFrequencies`, `NoFrequencies`,
  `FrequencyTable`, `MIN_SHARE`, `frequency_bits`,
  `FREQUENCY_COMPONENTS = ["name"]`, `frequency_key`, and
  `MatchingEngine::match_events_with_frequencies`. An exact name
  agreement takes its weight from the name's share; `match_events` uses
  `NoFrequencies`.
- `Evidence::components: Vec<ComponentBits>` (`#[serde(default)]`): every
  term of the sum, identifier and contradiction terms included; they add
  up to `weight_bits` exactly.

### Fixed — OQ-J in the evidence (T-7)

- A location or nested address that shares no comparable field is
  missing data in the evidence, not a disagreement (it weighed about
  −2.7 bits). `breakdown.location_score` and `score` keep the neutral
  `0.5`, unchanged.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Fixed — doc drift: stale MSRV 1.95/N-3 reference (2026-09-06)

`Cargo.toml` already declares `rust-version = "1.96"` (matching
`ci/msrv.txt` and the repository's current **N-2** policy), but the
`[0.8.0] - 2026-08-28` entry below still says `"1.95"` and "current stable minus
three" — the policy in effect when that entry was written, since
tightened. That entry is left as-written (a dated record of what was
true then); this entry is the correction, matching the pattern already
used elsewhere in the family (e.g. course-service T-29,
authentication-verifier AV-3, organization-matcher). No behaviour
change — `Cargo.toml`, `ci/msrv.txt`, and `scripts/ci-check.sh msrv`
already agreed on 1.96 before this change.

**Release status:** the `0.8.0` line below (current `Cargo.toml`
version) has **not** been published to crates.io — the latest published
release remains `0.7.0`. Recorded here per spec/10-open-questions.md T-5
so the release state is explicit rather than left for a reader to infer
from `Cargo.toml`'s lack of a `publish = false` marker.

### Changed
- MSRV raised to Rust 1.96 (N-2 policy tightened from N-3; see spec/rust-msrv-n-minus-2/index.md).

## [0.8.1] - 2026-10-17

### Changed

- Dependency refresh within semver ranges (proptest 1.12). No API change.

## [0.8.0] - 2026-08-28

> Not yet published to crates.io — see the `[Unreleased]` note above.

### Added — `relationships` and `tags` as weighted supporting components

Implements the design this crate's own spec had already recorded as
"planned, not yet implemented" ([§3 `Event.relationships` / `Event.tags`
fields](./spec/03-data-model.md), [§6.11 `relationships_score` / §6.12
`tags_score`](./spec/06-per-field-scoring-algorithms.md), [§7
`relationships_weight` / `tags_weight` = 0.05
each](./spec/07-configuration.md)). Follows the identical pattern landed
in `worker-matcher` 0.7.0 (T-33 / T-34), adapted to this crate's own
event-to-event vocabulary:

- **`RelationshipRef` / `RelationKind` (§6.11).** New public types
  `RelationKind` (`#[non_exhaustive]`: `Outer` / `Inner` — containment
  — and `ImmediatelyBefore` / `ImmediatelyAfter` — temporal adjacency)
  and `RelationshipRef { relation: RelationKind, event_id: String }`,
  re-exported from the crate root. `RelationshipRef::new` trims
  `event_id` and rejects an empty result. `Event` gains
  `relationships: Vec<RelationshipRef>` (default empty,
  `#[serde(default)]`), with `EventBuilder::add_relationship` /
  `::relationships` setters. Scored as typed-set Jaccard over
  `(relation, event_id)` pairs (`|A ∩ B| / |A ∪ B|`) into the new
  `MatchBreakdown::relationships_score` (`#[serde(default)]`), `None`
  when either side's list is empty. New
  `MatchConfig::relationships_weight` (default `0.05`) joins the
  renormalised weighted average.
- **`tags` (§6.12).** `Event` gains `tags: Vec<String>` (default empty,
  `#[serde(default)]`), with `EventBuilder::add_tag` / `::tags` setters
  mirroring `keywords`. Tags are stored verbatim and compared
  case-insensitively at scoring time (consistent with the crate's
  normalise-at-match-time convention for names / organizer / performers)
  as set Jaccard (`|A ∩ B| / |A ∪ B|`) into the new
  `MatchBreakdown::tags_score` (`#[serde(default)]`), `None` when either
  side's list is empty. New `MatchConfig::tags_weight` (default `0.05`)
  joins `relationships_weight` in the renormalised average.
- Both fields are purely additive and **not** identifying on their own
  (`Event::validate` is unchanged — still just `name`) and **not**
  consulted by `deterministic_match`. Neither field participates in the
  weighted average unless populated on *both* sides, so existing callers
  that never set `relationships`/`tags` see byte-identical scores before
  and after this release — the two new default weights simply never
  enter the denominator for them.
- `agents/matching-algorithm.md`'s default-weight table gains
  Relationships / Tags rows. `spec/03-data-model.md`,
  `spec/05-matching-pipeline.md`, `spec/06-per-field-scoring-algorithms.md`,
  and `spec/07-configuration.md` drop their "planned, not yet
  implemented" callouts — `Event` now carries 26 fields,
  `MatchBreakdown` 13, and twelve weighted components participate in
  the pipeline.
- Minor version bump (pre-1.0): per `agents/release.md`, a
  default-weight addition that changes computed behaviour once the new
  fields are populated — plus two new public types and four new public
  struct fields — is a minor bump, not a patch.

## [0.7.0] - 2026-08-24

### Changed — coordinate fields named for their units (BREAKING)

- **`Location::latitude` / `Location::longitude` renamed to
  `latitude_as_decimal_degrees` / `longitude_as_decimal_degrees`**,
  across the Rust struct, the `Location` builder setters
  (`with_latitude`/`with_longitude` keep their names but now set the
  renamed field), and the serde JSON wire format — there is no serde
  alias for the old keys, so this is a breaking change for any caller
  constructing a `Location` by struct literal (blocked by
  `#[non_exhaustive]`) or deserialising JSON that used the old field
  names.
- The companion to the place-matcher rename landing the same day (same
  commit, both matcher crates): the fields now say what unit they hold,
  so a reader cannot mistake degrees for radians without opening the
  spec.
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

### Documentation — spec/AGENTS accuracy pass (DOC-3)

No behaviour change. Fixed two classes of documentation drift found during
the family-wide matcher-crate doc audit:

- **`agents/*.md` still described the pre-0.5.0 place-matcher domain.**
  `architecture.md`, `coding-style.md`, `matching-algorithm.md`,
  `normalization.md`, `release.md`, `security-and-privacy.md`, and
  `spec-driven-development.md` all still referenced `Place`, `PlaceBuilder`,
  `PlaceCategory`, `PlaceId`/`PlaceIdScheme`, `match_places`, coordinates-only
  scoring weights, and a fabricated `MatchingEngine::score_phone` /
  `phone_default_country` / `gmail_dot_folding` matcher path — none of which
  exist in the current `Event`-domain code (`Event` has no `phone` or
  `email` field at all; `normalize_phone*`/`normalize_email` are unused by
  `match_events` and remain library-only utilities). Rewritten against the
  actual `src/models.rs` / `src/matcher.rs` surface, including the
  correct default-weight table (name/start_date/end_date/location/
  category/country_code/event_ids/organizer/performers/url) and a note
  that this crate does **not** implement window-overlap temporal scoring
  (`spec.md` §10 OQ-C is still open).
- **`spec/03-data-model.md`, `spec/05-matching-pipeline.md`,
  `spec/06-per-field-scoring-algorithms.md`, and `spec/07-configuration.md`
  presented the planned `relationships`/`tags` fields, their
  `MatchBreakdown`/`MatchConfig` members, and §5.2.1's "eleven weighted
  components" as already-shipped fact** (`Event` carries 24 fields and
  `MatchBreakdown` 11 today, not 26/13) — contradicting this crate's own
  §9.3 "code wins on divergence" rule and the honest "implementation
  pending" framing already used elsewhere in this CHANGELOG. Added
  explicit "planned, not yet implemented" callouts rather than deleting
  the design; §6.11/§6.12 and the two `*_weight` config rows are otherwise
  unchanged, since they document the target design that CHANGELOG.md's
  own pending entries below track.

### Added — cargo-fuzz harness (SEC-I2)

- A `fuzz/` [`cargo-fuzz`](https://rust-fuzz.github.io/book/) crate with
  three coverage-guided libFuzzer targets, adopting the person-matcher
  reference scaffolding: `match_events` (deserialize a JSON `[event_a, event_b]`
  tuple → `MatchingEngine::match_events`; finite score in `[0,1]`, both orders),
  `normalizer` (the pure `Normalizer` helpers — name / postcode / phone / E.164 / address / phonetic / email / ISO-8601 — over arbitrary
  UTF-8, never-panic), and `scorer` (the pure `Scorer` similarities;
  finite in `[0,1]`). Run on nightly: `cargo +nightly fuzz run <target>`
  (see `fuzz/README.md`). The `fuzz/` crate is standalone (not a workspace
  member), so it never affects the crate’s normal stable build/test/clippy.
  Verified: `cargo +nightly fuzz build` compiles all three targets and
  short time-boxed campaigns run clean (millions of execs, no panics).

### Security

- **SEC-M2** — the deterministic `name_and_start_date_match` short-circuit
  now guards against empty normalised names: a `name` that normalises to an
  empty string (e.g. `"###"`, `"  "`) no longer satisfies the name leg, so
  two unrelated events sharing only an empty name plus a start_date can no
  longer deterministically match. Added a regression test.

### Fixed

- Formatting drift in `examples/location_matching.rs` and
  `tests/integration_tests.rs` (builder chains and long `println!`/
  `assert!` lines were not rustfmt-formatted); `cargo fmt --check` is
  clean again. No behaviour change.

## [0.6.1] - 2026-06-15

### Documentation — spec/doc harmonisation pass

- Fixed the install snippet in `README.md` / `index.md` to
  `event-matcher = "0.6"` (was `"0.4"`, which is the upgrade-incompatible
  place-matcher line per `spec/09-public-api-contract-semver.md`).
- Reconciled this CHANGELOG with `Cargo.toml` `version = "0.6.1"`: the
  0.5.0 place→event domain change now lives under its own dated [0.5.0]
  section, and [0.6.0] / [0.6.1] are released sections.
- Fixed `scripts/spec-drift-check.sh`: it previously grepped for a
  non-existent top-level `spec.md`; it now matches any path under
  `spec/`, and the watched source pattern was widened from `src/matcher.rs`
  to also cover `src/scorer.rs`, `src/normalizer.rs`, `src/models.rs`.
- Added integration tests pinning the coordinates location sub-score, the
  all-empty-`Location` neutral-`0.5` fallback, the house-number-weighted
  line-1 address blend, the phonetic-bonus direction (nudges up, never
  down), and the §11.1 Glastonbury renormalised score (`≈ 0.976`).
- Added a `location_matching` example demonstrating the coordinates path
  and strict-mode rejection (§11.3).

## [0.6.0] - 2026-06-10

### Changed — version-aligned with the matcher-family `chrono` elimination

- Bumped to 0.6.0. `event-matcher` carries no date dependency and
  `chrono` is not in the manifest. No functional change.

### Added — adapter-contract test (CI guardrail for the public API)

- New `tests/adapter_contract.rs` (14 tests). Pins every public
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
  breakage deliberate. Precedent: worker-matcher 0.3.0 renamed
  `se_personnummer` → `se_workernummer`, silently breaking
  `person-service`; the contract test would have caught that.
- Documented in `agents/testing.md` and `index.md` (Common Tasks
  table) and cross-referenced from `spec.md` (§18.5 for person /
  worker — full §1–§25 shape; §9 callout for place / thing / event —
  shorter §1–§13 shape).

## [0.5.0] - 2026-06-09

**Domain change.** 0.5.0 repurposes the crate from geographic *place* matching to **event matcher** modelled on [schema.org/Event](https://schema.org/Event). Prior 0.4.x releases matched landmarks, natural features, chain branches, and administrative areas; 0.5.0 matches festivals, conferences, concerts, sports fixtures, screenings, hackathons, meetups, theatre runs, and other instances of `schema:Event`. There is **no smooth upgrade path** from 0.4.x. Every public type, scoring component, and `MatchConfig` weight has been renamed or replaced. Pin to `0.4.x` for the place-matcher behaviour; treat the upgrade as an integration project against the new surface.

### Breaking — crate name
- Renamed from `Event-matcher` (non-conventional capital `E`) to `event-matcher` (Rust snake-case convention). The import path becomes `event_matcher::…`.

### Breaking — primary model
- `Place` → `Event`. `PlaceBuilder` → `EventBuilder`. The `Event` shape mirrors `schema:Event` field for field; see the README "Event model" table for the full mapping.
- `PlaceCategory` → `EventCategory`. Variants now enumerate the direct schema.org/Event subtypes (`BusinessEvent`, `ChildrensEvent`, `ComedyEvent`, `ConferenceEvent`, `CourseInstance`, `DanceEvent`, `DeliveryEvent`, `EducationEvent`, `EventSeries`, `ExhibitionEvent`, `Festival`, `FoodEvent`, `Hackathon`, `LiteraryEvent`, `MusicEvent`, `PerformingArtsEvent`, `PublicationEvent`, `SaleEvent`, `ScreeningEvent`, `SocialEvent`, `SportsEvent`, `TheaterEvent`, `VisualArtsEvent`, `Other(String)`).
- `PlaceId` → `EventId`. `PlaceIdScheme` → `EventIdScheme` with variants `Wikidata`, `Eventbrite`, `Meetup`, `Ticketmaster`, `Songkick`, `Bandsintown`, `Facebook`, `Luma`, `GoogleCalendar`, `ICalendarUid`, `Other(String)`.
- New enums `EventStatus` (`schema:EventStatusType`) and `EventAttendanceMode` (`schema:EventAttendanceModeEnumeration`).
- New `Location` struct gathers `venue_name`, `address`, `latitude`, `longitude`, and `virtual_url` — modelling the four `schema:Event.location` flavours (`Place` / `PostalAddress` / `Text` / `VirtualLocation`) inside a single field.

### Breaking — `Event` fields vs. former `Place`
- **Removed (not schema.org/Event properties):** top-level `latitude`/`longitude` (moved into `Location`), `phone`, `email`, `altitude_as_metre`, `elevation_as_metre`, `area_as_metre_2`.
- **Renamed:** `place_ids` → `event_ids`. `maximum_capacity_count` → `maximum_attendee_capacity`.
- **Added (schema.org/Event properties):** `description`, `url`, `keywords`, `in_language`, `typical_age_range`, `start_date`, `end_date`, `door_time`, `previous_start_date`, `event_status`, `event_attendance_mode`, `location`, `organizer`, `performers`, `maximum_physical_attendee_capacity`, `maximum_virtual_attendee_capacity`, `is_accessible_for_free`, `super_event_id`.
- Retained: `name`, `alternate_names`, `country_code_as_iso_3166_1_alpha_2`, `local_id`.

### Breaking — engine API
- `MatchingEngine::match_places` → `MatchingEngine::match_events`. `match_one_to_many` and `rank_one_to_many` take `&Event` / `&[Event]`.
- `deterministic_match` now returns `true` iff the events share any external `EventId` pair, OR both have a normalised name equality AND a `start_date` that parses to the same Unix instant. The previous `name + postcode` rule is removed.

### Breaking — `MatchConfig` weight table
- Removed: `coordinates_weight`, `coordinates_scale_metres`-as-primary, `address_weight`, `place_ids_weight`, `phone_weight`, `email_weight`, `gmail_dot_folding`, `phone_default_country`.
- Added: `start_date_weight` (`0.25`), `start_date_scale_seconds` (`3600.0`), `end_date_weight` (`0.05`), `location_weight` (`0.15`), `coordinates_scale_metres` (`100.0`, now scoped to the location sub-score), `event_ids_weight` (`0.15`), `organizer_weight` (`0.04`), `performers_weight` (`0.02`), `url_weight` (`0.02`).
- Adjusted: `name_weight` (`0.20`, unchanged), `category_weight` (`0.10` → `0.08`), `country_code_weight` (`0.05` → `0.04`).

### Breaking — `MatchBreakdown` fields
- Removed: `coordinates_score`, `address_score`, `place_ids_score`, `phone_score`, `email_score`.
- Added: `start_date_score`, `end_date_score`, `location_score`, `event_ids_score`, `organizer_score`, `performers_score`, `url_score`.
- Retained: `name_score`, `name_phonetic_score`, `category_score`, `country_code_score`.

### Added — scorer / normaliser
- `Scorer::seconds_between(t1, t2)` — absolute difference in seconds between two ISO 8601 timestamps. Returns `None` on unparseable input.
- `Scorer::start_date_score(diff_seconds, scale_seconds)` — Gaussian-decay similarity for temporal differences. Same shape as `Scorer::coordinates_score`.
- `Normalizer::parse_iso8601_unix_seconds(s)` — total parser over ISO 8601 / RFC 3339 date and date-time strings. Accepts `YYYY-MM-DD`, `…T…Z`, `…±HH:MM`, fractional seconds. Returns `None` on out-of-range or malformed input.

### Retained from 0.4.x
- `Address`, `Normalizer` (string and address utilities), `Scorer` (Jaro-Winkler, Levenshtein, Combined, Haversine), `SimilarityAlgorithm`, `Confidence` bands, `MatchingError`, `Result`, and all serde round-trip guarantees.
- `#![forbid(unsafe_code)]`, panic-free library code, `Send + Sync` engine, weight-renormalised scoring that skips missing fields without penalty.

---

Earlier history has moved to keep this file under 40 KB:

- [`CHANGELOG-archive.md`](./CHANGELOG-archive.md) — released
  place-matcher versions ([0.3.0], [0.1.0]) and the [0.4.0] inherited
  history.
- [`CHANGELOG-pre-event-rebrand.md`](./CHANGELOG-pre-event-rebrand.md)
  — pre-0.5.0 "Unreleased" entries authored under the
  `place-matcher` name that never shipped.
