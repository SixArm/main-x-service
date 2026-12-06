# Changelog

All notable changes to this crate are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md) — single source of truth;
> [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Fixed — an unusable evidence bar could prove any pair (AUD-G3)

- A zero or negative `proof_bits` reported `Proven` for a pair with little or
  no evidence. Deserializing such a `MatchConfig` now fails, and one built in
  code never yields `Proven` (`agents/share/match-evidence.md`).

### Added — the demo binary is tested

- `tests/demo.rs` runs the demo and checks each example shows what its
  heading claims, so a library change cannot silently break or empty an
  example. The bin target is `test = false`: it has no unit tests, and its
  empty test harness was being counted as uncovered.

### Added — match evidence (`agents/share/match-evidence.md`)

- `src/evidence.rs`: Fellegi–Sunter log-likelihood evidence beside the
  similarity score — `component_bits`, `AGREE_AT`/`DISAGREE_AT`,
  `IDENTIFIER_BITS`, a per-component `m`/`u` table, and the
  `Evidence`, `Contradiction` and `MatchStrength` types (re-exported
  from the crate root).
- `MatchResult::evidence` (`#[serde(default)]`): `weight_bits`,
  `fields_compared`, `contradictions` (disjoint values under a
  deterministic scheme, or disjoint tax ids in one jurisdiction) and
  `strength` (`Contradicted` / `Proven` / `Consistent` / `NonMatch`).
  Computed on the deterministic short-circuit path too, where the
  returned score and breakdown are unchanged.
- `MatchConfig::proof_bits` (default `30`, `#[serde(default)]`),
  checked finite and positive by `validated()`.

`score`, `is_match` and `confidence` are unchanged. A struct literal of
`MatchConfig` or `MatchResult` must now name the new field (or use
`..Default::default()`).

### Added — correlated groups, value frequencies, evidence terms (`match-evidence.md` §6–§8)

- `CORRELATED_GROUPS` — `[address, jurisdiction]`, `[keywords, tags]`,
  `[name, url]` — with `CORRELATED_DISCOUNT` (0.5), `group_bits` and
  `strongest_first`: within a group the strongest term counts in full and
  the rest at half, for agreements and disagreements alike.
- `ValueFrequencies`, `NoFrequencies`, `FrequencyTable` (`from_counts`,
  `insert`), `MIN_SHARE`, `frequency_bits`, `FREQUENCY_COMPONENTS`
  (`["name"]`) and `frequency_key` (the legal-suffix-stripped name);
  `MatchingEngine::match_organizations_with_frequencies` weighs an exact
  name agreement by that name's own share of records.
- `ComponentBits` and `Evidence.components` (`#[serde(default)]`): every
  term of the sum, including `identifier` and
  `contradiction:identifier:<scheme>`; they add up to `weight_bits`.

`score`, `is_match` and `confidence` are unchanged, and
`match_organizations` gives the same result as before apart from the
correlated discount on `weight_bits` (the richest identical record goes
from 52.74 to 45.36 bits, still `Proven`). `Evidence::compute` takes a
new `frequency_shares` argument.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Fixed — doc drift: stale MSRV 1.95/N-3 reference (2026-09-06)

`Cargo.toml` already declares `rust-version = "1.96"` (matching
`ci/msrv.txt` and the repository's current **N-2** policy), but the
`[0.1.0] - 2026-08-26` entry below still says `"1.95"` and
"current-stable-minus-three" — the policy in effect when that entry was
written, since tightened. That entry is left as-written (a dated record
of what was true then); this entry is the correction, matching the
pattern already used for course-service (T-29) and
authentication-verifier (AV-3). No behaviour change — `Cargo.toml`,
`ci/msrv.txt`, and `scripts/ci-check.sh msrv` already agreed on 1.96
before this change.

### Added — postal-code exact-anchor boost for address matching (§23)

An exact fold-match on postal code — a strong, fine-grained locality
signal, especially for alphanumeric schemes (UK/Canada) — previously
only ever contributed its plain `0.20` weight to the address
component's weighted average, exactly like every other field. Added
`POSTAL_CODE_ANCHOR_BONUS` (`0.10`) and `POSTAL_CODE_ANCHOR_CEILING`
(`0.95`) to `src/matcher.rs`, mirroring the existing name-component
Soundex bonus (`PHONETIC_BONUS`/`PHONETIC_CEILING`): when both sides'
postal codes are present and fold-equal, `address_score` nudges its
weighted average up by the bonus (capped at the ceiling) after
computing it, so a shared postal code corroborates a partially- or
fuzzily-disagreeing street/locality/region rather than being diluted
into a single field's share of the average. Never fires on a blank
(post-fold) postal code, and never on a one-sided postal code. Three
new unit tests in `src/matcher.rs` pin the boosted amount exactly
(reconstructing the pre-anchor weighted average by hand), the
blank-postal-code no-op, and the one-sided-postal-code no-op. See
spec/index.md §10.

### Added — fuzz/property coverage for `relationships`/`tags` (ORGM-T2)

These two components had zero presence in the fuzz/property harnesses —
only the hand-written unit tests in `src/matcher.rs` exercised them.
`tests/property_tests.rs`'s `org_strategy()` now generates
`relationships` (via a new `RelationshipRef` struct literal, so the
possibly-empty/malformed `organization_id` `RelationshipRef::new` would
reject is exercised too) and `tags`, so the four existing never-panic /
bounded-score / symmetric-matching properties now cover both fields with
no new property needed. `fuzz/fuzz_targets/match_organizations.rs`
appends a relationship/tag derived from the raw fuzz bytes to both
organizations after the JSON-tuple decode (random byte mutation rarely
produces a populated `Vec` unseeded), so the field paths are reachable
on every run rather than depending on the corpus finding them by chance.
See spec/index.md ORGM-T2.

### Added — `MatchConfig::validated` guards against adversarial weights (ORGM-T1)

Every `MatchConfig` field is `pub` and directly settable, and nothing
validated them — a negative, `NaN`, or infinite weight (or an
out-of-range threshold) reached `scoring::weighted_average` unchecked,
where it could push a returned score outside `[0.0, 1.0]` or produce
`NaN`. Added the additive, opt-in `MatchConfig::validated(self) ->
Result<Self>`, rejecting a malformed weight or threshold with the new
`Error::InvalidConfig` variant; the plain struct literal is unchanged
for the common case. A new proptest generates adversarial-or-well-formed
weight vectors and confirms `validated`'s accept/reject boundary holds
and that an accepted config never produces an unbounded or NaN score.

## [0.2.0] - 2026-08-28

### Added — relationships and tags implemented in code (PRO-H7)

- **`RelationshipRef` / `RelationKind` (§14a).** New public types
  `RelationKind` (`#[non_exhaustive]`: `SubOrganizationOf`,
  `ParentOrganizationOf`, `SuccessorOf`, `PredecessorOf`) and
  `RelationshipRef { relation: RelationKind, organization_id: String }`,
  re-exported from the crate root. `RelationshipRef::new` trims
  `organization_id` and rejects an empty result. `Organization` gains
  `relationships: Vec<RelationshipRef>` (default empty,
  `#[serde(default)]`). Scored as typed-set Jaccard over `(relation,
  organization_id)` pairs (`|A ∩ B| / |A ∪ B|`) into the new
  `MatchBreakdown::relationships_score`, `None` when either side's list
  is empty. New `MatchConfig::relationships_weight` (default `0.05`)
  folded into the renormalised weighted average alongside the original
  six components.
- **`tags` (§14b).** `Organization` gains `tags: Vec<String>` (default
  empty, `#[serde(default)]`), stored verbatim and compared
  case-insensitively at scoring time via the existing `normalize::
  fold_set`. Scored as plain set Jaccard into the new
  `MatchBreakdown::tags_score`. Unlike the pre-existing `keywords`
  component (which returns `Some(0.0)` for a present-vs-absent
  disagreement), `tags_score` is `None` when either side's tag set is
  empty — matching `relationships_score`'s rule, not `keywords_score`'s.
  New `MatchConfig::tags_weight` (default `0.05`).
- Both fields are purely additive and **not** identifying on their own
  and **not** consulted by the deterministic short-circuit (§15/§16).
  Neither field participates in the weighted average unless populated
  on *both* sides, so existing callers that never set
  `relationships`/`tags` see byte-identical scores before and after
  this release.
- **Weight total is 1.10 across all eight `MatchConfig` fields, not
  1.0** — deliberate, not a rounding slip. The original six components
  are untouched at their documented values (still summing to 1.0
  themselves); `relationships_weight`/`tags_weight` are additive
  supporting weights layered on top. The renormalised weighted average
  (`weighted_average`) divides by the sum of *participating* weights, so
  this never pushes a score outside `[0.0, 1.0]` — it only means the two
  new components' contribution is proportionally smaller (~4.5% each
  rather than 5%) in the rare case all eight components score. See
  `MatchConfig`'s own rustdoc and spec §7 for the full reasoning; the
  `weight_total()` test-only invariant is scoped to the original six so
  it still asserts exactly 1.0, with a new, separate test pinning the
  two new weights' `0.05` defaults.
- Spec `spec/index.md` §5/§6/§7/§14a/§14b/§21/§23 move from "planned,
  not yet implemented" to current behaviour (§23's two task entries
  ticked). `agents/matching-algorithm.md`'s component table gains
  Relationships / Tags rows.
- 14 new tests: 8 unit tests in `src/matcher.rs` (relationships:
  identical/disjoint/partial-overlap/empty-either-side; tags: same four
  shapes) + 1 renormalisation sanity test pinning that an
  identical-name match still scores ~1.0 when both new fields are
  absent, + 1 new `config.rs` test pinning the `0.05` defaults, + 1
  `tests/public_api.rs` end-to-end case (absent → `None`, populated
  identically → `Some(1.0)` on both), + 3 new rustdoc doctests on the
  new types. 84/84 tests green (up from 70), fmt clean, clippy clean.
- Minor version bump (pre-1.0): per this crate's own precedent (the
  `weight_total()` / config default tests already distinguish additive
  vs core weights) and worker-matcher's identical T-33/T-34 rollout —
  two new public types, two new public struct fields on `Organization`,
  two new `MatchConfig` fields, and two new `MatchBreakdown` fields that
  change computed behaviour once populated is a minor bump, not a
  patch. `organization-service-with-axum`'s `Cargo.toml` declares this
  crate as an unconstrained path dependency
  (`organization-matcher = { path = "../organization-matcher-rust-crate" }`,
  no version string), so — unlike worker-matcher's 0.6.1→0.7.0 rollout,
  which broke `worker-service`'s pinned caret requirement — no
  downstream fix was needed; verified with a full `cargo check` /
  `cargo test` pass on `organization-service-with-axum` after the bump.

## [0.1.0] - 2026-08-26

### Added — Criterion benchmarks

- `benches/match_pair.rs`, matching the harness the other matcher crates
  carry. Four groups over the paths a downstream integrator actually
  exercises: single-pair scoring in three regimes (identical clone,
  fuzzy near-match through the full pipeline, unrelated pair), the
  deterministic short-circuits (a shared LEI, and a jurisdiction-scoped tax id), `rank` at 10 / 100 / 1000
  candidates with `Throughput::Elements` set so per-candidate cost and
  any super-linear scaling are visible directly, and the same fuzzy pair
  under each shipped config preset.
- Fixtures are built from `Organization::new` and derived deterministically from
  an index, so a candidate list of any size is reproducible without
  randomness.

### Added — declared MSRV (Rust 1.95)

- `Cargo.toml` now declares `rust-version = "1.95"`, the repository's
  **current stable minus three** floor
  (`spec/rust-msrv-n-minus-3/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.95 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption.

### Fixed — doc accuracy pass (DOC-3)

- **`spec/index.md` §5/§6/§7/§14a/§14b/§21 described the planned
  relationships/tags components in the present tense as if already
  implemented**, contradicting §23's own (correct) `[ ]` task entries
  for them within the same file — `relationships`/`tags` do not exist on
  `Organization`, `relationships_weight`/`tags_weight` do not exist on
  `MatchConfig`, and `relationships_score`/`tags_score` do not exist on
  `MatchBreakdown` (confirmed by reading `src/organization.rs`,
  `src/config.rs`, `src/scoring.rs`, and `src/lib.rs`'s re-export list —
  none mention them). Marked each section "planned, not yet
  implemented" with a pointer to §23, and corrected §21's compatibility
  list to the actual `lib.rs` re-exports. No code or test behaviour
  changed; this only fixes the spec's internal self-contradiction.
- **§24 Testing strategy named only the unit tests, `tests/public_api.rs`,
  and doctests** — missing the `proptest` property suite
  (`tests/property_tests.rs`, SEC-M6) and the `cargo-fuzz` harness
  (`fuzz/`, SEC-I2), both already landed earlier in this same
  `[Unreleased]` section. Added both; mirrored into
  `agents/testing.md`, which had the identical gap.
- Confirmed **SEC-M5** (LEI ISO 7064 MOD 97-10 / GLN GS1 mod-10
  check-digit validation) lives entirely in
  `organization-service-with-axum`'s `src/validation.rs` — this crate
  has no check-digit validators at all (`tests/property_tests.rs`'s own
  module doc says so explicitly). Nothing to change here; noted so a
  future pass doesn't go looking for it in the matcher.

### Added — cargo-fuzz harness (SEC-I2)

- A `fuzz/` [`cargo-fuzz`](https://rust-fuzz.github.io/book/) crate adopting
  the person-matcher reference scaffolding, with two coverage-guided
  libFuzzer targets: `match_organizations` (deserialize a JSON `[organization_a, organization_b]` tuple →
  `MatchingEngine::match_organizations`; finite score in `[0,1]`, both orders) and
  `normalize` (the pure `normalize` free functions — fold / legal name / domain / fold-set — over arbitrary
  UTF-8, never-panic). Two targets rather than the reference three because
  this crate exposes its similarity primitives only through the engine (the
  `scoring` module publishes no string-similarity functions). Run on nightly:
  `cargo +nightly fuzz run <target>` (see `fuzz/README.md`). The `fuzz/` crate
  is standalone (not a workspace member), so it never affects the crate’s
  normal stable build/test/clippy. Verified: `cargo +nightly fuzz build`
  compiles both targets and short campaigns run clean (millions of execs, no
  panics).

### Added

- **Property-based tests (SEC-M6).** Added `proptest` (dev-dependency,
  `1.11`) and `tests/property_tests.rs` proving the matcher and its pure
  helpers are robust on arbitrary UTF-8: the match engine (plus
  `match_one_to_many` / `rank` / `find_matches`) and the pure helpers
  (`normalize::{fold,legal_name,domain,fold_set}`, `phonetic::{soundex,same}`,
  `IdentifierScheme::is_deterministic`) **never panic**; `score` is always
  in `[0.0, 1.0]` and never NaN; matching is **symmetric** (score,
  `is_match`, `confidence`, deterministic flag); an identical clone of a
  well-formed organization **self-matches** (score ≥ threshold); `soundex`
  returns `Some` iff an ASCII-alpha anchor is present (code always four
  chars); and `Confidence::classify` is monotonic. Tests + dev-dep only —
  no library behaviour, weight, or threshold change.

- **Relationships component (spec-only; code follow-up tracked in spec §23).**
  Specced a typed organization-to-organization relationship signal:
  `relationships: Vec<RelationshipRef>` on `Organization`,
  `RelationshipRef { relation: RelationKind, organization_id }` with a
  `#[non_exhaustive] RelationKind` (`SubOrganizationOf` /
  `ParentOrganizationOf` — schema.org subOrganization / parentOrganization
  inverses; `SuccessorOf` / `PredecessorOf` — merger / rename / reorg
  inverses), a typed-set **Jaccard** `relationships_score` over
  `(relation, organization_id)` pairs (§14a, `None` when either side is
  empty), and a **supporting** `relationships_weight` (default `0.05`, §7)
  folded into the renormalised weighted average. Supporting signal only —
  shared references never single-handedly establish a match.

### Changed

- **Doc harmonization pass.** Corrected `agents/spec-driven-development.md`,
  which carried unadapted course-matcher residue: the "When To Update
  Which Section" table now maps §10 Address, §11 URL/domain, §12
  Jurisdiction, §13 Founding date, §14 Keywords (was course-matcher's
  organization-code / provider / educational-level rows); the
  CS101/`provider_id` anti-pattern was replaced with the
  organization-relevant TaxId-jurisdiction-gate (§15–§16) anti-pattern;
  and stale bare `spec.md` references were updated to `spec/index.md`.
- **index.md worked example.** Added a probabilistic multi-component
  walkthrough with a full numeric breakdown (name + address + url +
  founding date + keywords, renormalised → 0.849 / `Medium`).

### Added

- **Tests for previously-uncovered spec behaviour.** (1) Soundex bonus
  path through `name_score` (§9) — confirms the +0.05 lift on a
  Soundex-equal near-miss whose Jaro-Winkler is below the ceiling;
  (2) suffix-only names (`"The Co"` vs `"Inc"`) do not spuriously score
  ~1.0 via the `legal_name` never-empty fallback (§8); (3) one-sided
  `set_jaccard` keywords case returns `Some(0.0)` (§14).

- **Inaugural release (v0.1.0).** Pairwise organization-record matching
  modelled on schema.org/Organization, copy-adapted from the
  course-matcher template.
  - Domain model: `Organization` (name / legalName / alternateName /
    identifiers / url / sameAs / address / jurisdiction / foundingDate /
    keywords), `OrgIdentifier`, `IdentifierScheme`, `PostalAddress`.
  - **Deterministic short-circuits**: R-0 globally-unique identifiers
    (LEI, DUNS, ISO 6523, GLN, Wikidata, ROR, ISNI, VAT); R-1
    same-jurisdiction tax id; R-2 `same_as` URL overlap. Classification
    codes (NAICS/ISIC/SIC) and `Custom` never short-circuit.
  - **Probabilistic components**: name (legal-suffix-aware Jaro-Winkler
    + Soundex bonus), postal address (weighted field-by-field), url /
    domain, jurisdiction, founding date (by year), keywords (Jaccard) —
    renormalised over present components.
  - `MatchConfig` weights (name 0.35, address 0.20, url 0.15,
    jurisdiction 0.10, founding_date 0.10, keywords 0.10; threshold
    0.85) with `strict()` / `lenient()` presets.
  - Normalisation: `fold`, `legal_name` (legal-suffix stripping),
    `domain` (URL→registered domain), `fold_set`.
  - 45 embedded unit tests + a 11-test public-API integration suite +
    7 doctests. Green `cargo build`, clippy clean, rustfmt formatted.
