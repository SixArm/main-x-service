//! Thing matcher engine: deterministic and probabilistic algorithms.
//!
//! This is the orchestration layer of the crate. It pulls together the data
//! types from [`crate::models`], the text transformations from
//! [`crate::normalizer`], and the similarity primitives from
//! [`crate::scorer`] to produce a single answer about whether two `Thing`
//! records refer to the same item.
//!
//! ## Two strategies, one engine
//!
//! - [`MatchingEngine::deterministic_match`] — fast, binary. Returns `true`
//!   iff the two things share any `(property_id, value)` identifier, any
//!   `sameAs` URL, or the same canonical `url`.
//! - [`MatchingEngine::match_things`] — weighted probabilistic scoring,
//!   returning a [`MatchResult`] with per-field [`MatchBreakdown`].
//!
//! ## Example
//!
//! ```
//! use thing_matcher::{MatchingEngine, Thing};
//!
//! let a = Thing::builder()
//!     .name("Eiffel Tower")
//!     .url("https://www.toureiffel.paris/")
//!     .build();
//!
//! let b = Thing::builder()
//!     .name("La Tour Eiffel")
//!     .add_alternate_name("Eiffel Tower")
//!     .url("https://www.toureiffel.paris/")
//!     .build();
//!
//! let engine = MatchingEngine::default_config();
//! let result = engine.match_things(&a, &b);
//! assert!(result.is_match);
//! ```

use crate::evidence::{Evidence, NoFrequencies, ValueFrequencies};
use crate::models::{Identifier, RelationKind, RelationshipRef, Thing};
use crate::normalizer::Normalizer;
use crate::scorer::{Scorer, SimilarityAlgorithm};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Refuse an evidence bar that is not finite and positive: at or below zero,
/// a pair with no evidence at all would be `Proven`.
fn deserialize_proof_bits<'de, D>(deserializer: D) -> std::result::Result<f64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let bits = <f64 as serde::Deserialize>::deserialize(deserializer)?;
    if bits.is_finite() && bits > 0.0 {
        Ok(bits)
    } else {
        Err(serde::de::Error::custom(
            "proof_bits must be finite and positive",
        ))
    }
}

/// Tunable configuration for the matching engine.
///
/// All weights are dimensionless and contribute to a renormalised weighted
/// sum — they do not need to add to `1.0`. The matching pipeline divides
/// the weighted sum by the sum of *participating* weights so that missing
/// fields neither contribute nor penalise. The score is then compared
/// against [`MatchConfig::match_threshold`] to produce the `is_match`
/// boolean.
///
/// Two presets cover most needs:
///
/// - [`MatchConfig::strict`]  — `match_threshold = 0.95`, `strict_mode = true`.
/// - [`MatchConfig::lenient`] — `match_threshold = 0.65`, phonetic on.
///
/// # Example
///
/// ```
/// use thing_matcher::{MatchConfig, SimilarityAlgorithm};
///
/// let custom = MatchConfig {
///     match_threshold: 0.80,
///     name_weight: 0.30,
///     description_weight: 0.10,
///     disambiguating_description_weight: 0.05,
///     identifiers_weight: 0.25,
///     url_weight: 0.05,
///     same_as_weight: 0.15,
///     image_weight: 0.03,
///     main_entity_of_page_weight: 0.02,
///     additional_types_weight: 0.05,
///     relationships_weight: 0.05,
///     tags_weight: 0.05,
///     use_phonetic_matching: true,
///     name_algorithm: SimilarityAlgorithm::Combined,
///     strict_mode: false,
///     proof_bits: 30.0,
/// };
/// assert_eq!(custom.match_threshold, 0.80);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchConfig {
    /// Threshold score for considering two things a match (`0.0..=1.0`).
    pub match_threshold: f64,

    /// Weight for name similarity (best-of cartesian product across the
    /// primary `name` and `alternate_names` on both sides).
    pub name_weight: f64,

    /// Weight for free-form `description` similarity.
    pub description_weight: f64,

    /// Weight for `disambiguatingDescription` similarity.
    pub disambiguating_description_weight: f64,

    /// Weight for "shared identifier" (1.0 if any `(property_id, value)`
    /// pair is shared, 0.0 otherwise).
    pub identifiers_weight: f64,

    /// Weight for canonical `url` exact match (after URL normalisation).
    pub url_weight: f64,

    /// Weight for `sameAs` URL set similarity (Jaccard).
    pub same_as_weight: f64,

    /// Weight for `image` URL exact match (after URL normalisation).
    pub image_weight: f64,

    /// Weight for `mainEntityOfPage` URL exact match (after URL
    /// normalisation).
    pub main_entity_of_page_weight: f64,

    /// Weight for `additionalType` URI set similarity (Jaccard).
    pub additional_types_weight: f64,

    /// Weight for relationship-set similarity: typed-set Jaccard over
    /// `(relation, thing_id)` pairs (see [`crate::RelationshipRef`]).
    /// Defaults to `0.05` — a **supporting** signal only: two records
    /// referencing the same related things are weakly more likely the
    /// same thing, but the field never identifies on its own and does
    /// not participate when either side has no relationships recorded.
    /// See spec §5.9.1 / §6.6.
    pub relationships_weight: f64,

    /// Weight for tag-set similarity: set Jaccard over the
    /// case-insensitively normalised tag sets. Defaults to `0.05` — a
    /// **supporting** signal only, analogous to
    /// [`Self::relationships_weight`]: two records sharing the same
    /// operator-applied tags are weakly more likely the same thing, but
    /// does not participate when either side has no tags recorded. See
    /// spec §5.9.2 / §6.8.
    pub tags_weight: f64,

    /// Whether to add a phonetic-name bonus when both names sound alike.
    pub use_phonetic_matching: bool,

    /// Similarity algorithm to use when comparing names.
    pub name_algorithm: SimilarityAlgorithm,

    /// Reserved flag for stricter deterministic enforcement.
    pub strict_mode: bool,

    /// Evidence, in bits, at which a non-contradicted pair is
    /// [`crate::MatchStrength::Proven`]. Default `30` (a million records at one
    /// false merge in a thousand). Does not affect `score` or `is_match`.
    /// See `agents/share/match-evidence.md` §4 and spec §5.12.
    #[serde(
        default = "default_proof_bits",
        deserialize_with = "deserialize_proof_bits"
    )]
    pub proof_bits: f64,
}

/// Serde default for [`MatchConfig::proof_bits`].
fn default_proof_bits() -> f64 {
    crate::evidence::DEFAULT_PROOF_BITS
}

impl Default for MatchConfig {
    /// Production-ready defaults.
    ///
    /// ```
    /// use thing_matcher::{MatchConfig, SimilarityAlgorithm};
    /// let c = MatchConfig::default();
    /// assert!((c.match_threshold - 0.80).abs() < 1e-9);
    /// assert!(matches!(c.name_algorithm, SimilarityAlgorithm::Combined));
    /// ```
    fn default() -> Self {
        Self {
            match_threshold: 0.80,
            name_weight: 0.30,
            description_weight: 0.10,
            disambiguating_description_weight: 0.05,
            identifiers_weight: 0.25,
            url_weight: 0.05,
            same_as_weight: 0.15,
            image_weight: 0.03,
            main_entity_of_page_weight: 0.02,
            additional_types_weight: 0.05,
            relationships_weight: 0.05,
            tags_weight: 0.05,
            use_phonetic_matching: false,
            name_algorithm: SimilarityAlgorithm::Combined,
            strict_mode: false,
            proof_bits: default_proof_bits(),
        }
    }
}

impl MatchConfig {
    /// A stricter preset: `match_threshold = 0.95`, `strict_mode = true`.
    ///
    /// Use when callers must rely on the answer and false positives are
    /// more dangerous than false negatives.
    ///
    /// ```
    /// use thing_matcher::MatchConfig;
    /// let c = MatchConfig::strict();
    /// assert!((c.match_threshold - 0.95).abs() < 1e-9);
    /// assert!(c.strict_mode);
    /// ```
    #[must_use]
    pub fn strict() -> Self {
        Self {
            match_threshold: 0.95,
            strict_mode: true,
            ..Default::default()
        }
    }

    /// A more forgiving preset: `match_threshold = 0.65`, phonetic matching on.
    ///
    /// Use when triaging large candidate sets where false negatives are
    /// worse than false positives.
    ///
    /// ```
    /// use thing_matcher::MatchConfig;
    /// let c = MatchConfig::lenient();
    /// assert!((c.match_threshold - 0.65).abs() < 1e-9);
    /// assert!(c.use_phonetic_matching);
    /// ```
    #[must_use]
    pub fn lenient() -> Self {
        Self {
            match_threshold: 0.65,
            use_phonetic_matching: true,
            ..Default::default()
        }
    }
}

/// Qualitative confidence band derived from the probabilistic
/// [`MatchResult::score`].
///
/// The bands are fixed across all `MatchConfig` presets — they do **not**
/// follow `match_threshold`. They are intended for triage UIs and audit
/// logs where a coarse High/Medium/Low summary is more useful than the
/// raw float. The `is_match` boolean remains the authoritative go/no-go
/// signal because it incorporates the configured threshold.
///
/// Boundaries:
///
/// | Score range | Band |
/// |---|---|
/// | `score >= 0.90` | `High` |
/// | `0.75 <= score < 0.90` | `Medium` |
/// | `score < 0.75` | `Low` |
///
/// # Examples
///
/// ```
/// use thing_matcher::Confidence;
///
/// assert_eq!(Confidence::from_score(0.99), Confidence::High);
/// assert_eq!(Confidence::from_score(0.90), Confidence::High);   // inclusive
/// assert_eq!(Confidence::from_score(0.85), Confidence::Medium);
/// assert_eq!(Confidence::from_score(0.75), Confidence::Medium); // inclusive
/// assert_eq!(Confidence::from_score(0.50), Confidence::Low);
/// assert_eq!(Confidence::from_score(0.00), Confidence::Low);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confidence {
    /// Score is at or above `0.90`. Strong match; safe to act on with
    /// minimal review.
    High,
    /// Score is in `0.75..0.90`. Medium-confidence match; the per-field
    /// [`MatchBreakdown`] should be inspected before downstream use.
    Medium,
    /// Score is below `0.75`. Treat as a candidate at best; require
    /// additional evidence before treating as the same thing.
    Low,
}

impl Confidence {
    /// Bucket a probabilistic score into one of the three bands.
    ///
    /// The function is total over `f64`: NaN inputs degrade to `Low`,
    /// negative scores degrade to `Low`, scores above `1.0` are treated
    /// as `High`. In practice the matcher only ever produces values in
    /// `[0.0, 1.0]`, so callers shouldn't encounter the degenerate
    /// inputs.
    ///
    /// ```
    /// use thing_matcher::Confidence;
    ///
    /// assert_eq!(Confidence::from_score(f64::NAN), Confidence::Low);
    /// assert_eq!(Confidence::from_score(-0.5),     Confidence::Low);
    /// assert_eq!(Confidence::from_score(2.0),      Confidence::High);
    /// ```
    #[must_use]
    pub fn from_score(score: f64) -> Self {
        if score >= 0.90 {
            Confidence::High
        } else if score >= 0.75 {
            Confidence::Medium
        } else {
            Confidence::Low
        }
    }
}

/// Outcome of a probabilistic thing match.
///
/// Contains the overall renormalised `score`, the threshold-derived
/// `is_match` boolean, a coarse [`Confidence`] band, and a per-field
/// [`MatchBreakdown`] for audit.
///
/// `MatchResult` implements `Serialize + Deserialize` so it can be persisted
/// or returned over an API.
///
/// ```
/// use thing_matcher::{Confidence, MatchingEngine, Thing};
///
/// let t = Thing::builder().name("Eiffel Tower").build();
/// let q = t.clone();
/// let result = MatchingEngine::default_config().match_things(&t, &q);
/// assert_eq!(result.confidence, Confidence::High);
///
/// // Round-trip through JSON.
/// let json = serde_json::to_string(&result).unwrap();
/// let back: thing_matcher::MatchResult = serde_json::from_str(&json).unwrap();
/// assert!((result.score - back.score).abs() < 1e-12);
/// assert_eq!(result.is_match, back.is_match);
/// assert_eq!(result.confidence, back.confidence);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchResult {
    /// Overall match score in `[0.0, 1.0]`.
    pub score: f64,

    /// `true` if `score >= MatchConfig::match_threshold`.
    pub is_match: bool,

    /// Coarse confidence band derived from `score`. Defaults to
    /// [`Confidence::Low`] on legacy JSON payloads that pre-date the field.
    #[serde(default = "default_confidence")]
    pub confidence: Confidence,

    /// Per-field score contributions for explainability.
    pub breakdown: MatchBreakdown,

    /// How much the compared data *proves*, beside the similarity
    /// `score`: Fellegi–Sunter weight in bits, contradictions, and a
    /// [`crate::MatchStrength`]. Defaults to an empty `NonMatch` evidence on
    /// JSON that pre-dates the field. See spec §5.12.
    #[serde(default)]
    pub evidence: Evidence,
}

/// Backstop for legacy `MatchResult` JSON payloads that lack the
/// `confidence` field. Returns `Confidence::Low` so a deserialised
/// payload that pre-dates the field is unambiguously flagged as
/// "needs re-scoring".
fn default_confidence() -> Confidence {
    Confidence::Low
}

/// Per-field score breakdown returned with every [`MatchResult`].
///
/// Each field is `Option<f64>`:
///
/// - `Some(score)` — the field was scored; the value is in `[0.0, 1.0]`.
/// - `None` — the field was missing on at least one side and so did not
///   participate in the weighted sum.
///
/// The breakdown exists so an auditor can see *why* a match was
/// flagged. Do not throw it away in downstream services.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchBreakdown {
    /// Best-of-cartesian-product similarity across (primary name +
    /// alternate names) on both sides, using the configured algorithm.
    pub name_score: Option<f64>,
    /// Maximum Soundex match across the same name pairs. `None` when
    /// `use_phonetic_matching` is false or either side has no names.
    pub name_phonetic_score: Option<f64>,
    /// `Combined` similarity over `description`, after `normalize_text`.
    /// `None` if either side is absent.
    pub description_score: Option<f64>,
    /// `Combined` similarity over `disambiguatingDescription`, after
    /// `normalize_text`. `None` if either side is absent.
    pub disambiguating_description_score: Option<f64>,
    /// `1.0` if both `identifiers` non-empty and they share any
    /// `(property_id, value)` pair; `0.0` if both non-empty but none
    /// shared; `None` if either side is empty.
    pub identifiers_score: Option<f64>,
    /// `1.0` if both `url`s normalise to the same string; `0.0`
    /// otherwise; `None` if either side is absent.
    pub url_score: Option<f64>,
    /// Jaccard set similarity over the union of `sameAs` URLs after
    /// `normalize_url`. `None` if both sides are empty.
    pub same_as_score: Option<f64>,
    /// `1.0` if both `image`s normalise to the same string; `0.0`
    /// otherwise; `None` if either side is absent.
    pub image_score: Option<f64>,
    /// `1.0` if both `mainEntityOfPage`s normalise to the same string;
    /// `0.0` otherwise; `None` if either side is absent.
    pub main_entity_of_page_score: Option<f64>,
    /// Jaccard set similarity over the union of `additionalType` URIs
    /// after `normalize_url`. `None` if both sides are empty.
    pub additional_types_score: Option<f64>,
    /// Score for relationship-set similarity: typed-set Jaccard over
    /// `(relation, thing_id)` pairs, `|A ∩ B| / |A ∪ B|`. `None` when
    /// either side has no relationships recorded. See
    /// [`crate::RelationshipRef`]; spec §5.9.1 / §6.6.
    #[serde(default)]
    pub relationships_score: Option<f64>,
    /// Score for tag-set similarity: set Jaccard over the
    /// case-insensitively normalised tag sets, `|A ∩ B| / |A ∪ B|`.
    /// `None` when either side has no tags recorded. Spec §5.9.2 / §6.8.
    #[serde(default)]
    pub tags_score: Option<f64>,
}

/// Thing matcher engine.
///
/// The engine is **immutable after construction** and cheap to clone (it
/// owns only a [`MatchConfig`]). Construct one and call its methods from
/// any thread.
///
/// ```
/// use thing_matcher::{MatchConfig, MatchingEngine};
///
/// let engine_a = MatchingEngine::default_config();
/// let engine_b = MatchingEngine::new(MatchConfig::strict());
/// # let _ = (engine_a, engine_b);
/// ```
pub struct MatchingEngine {
    config: MatchConfig,
}

impl MatchingEngine {
    /// Construct an engine with the given configuration.
    ///
    /// ```
    /// use thing_matcher::{MatchConfig, MatchingEngine};
    /// let engine = MatchingEngine::new(MatchConfig::lenient());
    /// # let _ = engine;
    /// ```
    #[must_use]
    pub fn new(config: MatchConfig) -> Self {
        Self { config }
    }

    /// Construct an engine with [`MatchConfig::default`].
    ///
    /// ```
    /// use thing_matcher::MatchingEngine;
    /// let engine = MatchingEngine::default_config();
    /// # let _ = engine;
    /// ```
    #[must_use]
    pub fn default_config() -> Self {
        Self::new(MatchConfig::default())
    }

    /// Compare two things probabilistically and return a [`MatchResult`].
    ///
    /// The score is the weight-renormalised sum of every component that
    /// scored on both records. Missing fields are skipped, not penalised.
    ///
    /// ```
    /// use thing_matcher::{MatchingEngine, Thing};
    ///
    /// let t = Thing::builder()
    ///     .name("Eiffel Tower")
    ///     .url("https://www.toureiffel.paris/")
    ///     .build();
    ///
    /// let result = MatchingEngine::default_config().match_things(&t, &t);
    /// assert!(result.is_match);
    /// assert!(result.score > 0.99);
    /// ```
    #[must_use]
    pub fn match_things(&self, thing1: &Thing, thing2: &Thing) -> MatchResult {
        self.match_things_with_frequencies(thing1, thing2, &NoFrequencies)
    }

    /// [`Self::match_things`], with value frequencies adjusting the
    /// evidence for an exact agreement on a [`FREQUENCY_COMPONENTS`]
    /// component (spec §5.12; `agents/share/match-evidence.md` §7).
    /// `score`, `is_match`, `confidence` and `breakdown` are identical to
    /// [`Self::match_things`]; only `evidence` can differ.
    ///
    /// [`FREQUENCY_COMPONENTS`]: crate::evidence::FREQUENCY_COMPONENTS
    ///
    /// ```
    /// use thing_matcher::evidence::{frequency_key, FrequencyTable};
    /// use thing_matcher::{MatchingEngine, Thing};
    ///
    /// let a = Thing::builder().name("USB Cable").build();
    /// let mut common = FrequencyTable::new();
    /// common.insert("name", frequency_key("name", "USB Cable").unwrap(), 0.01);
    ///
    /// let engine = MatchingEngine::default_config();
    /// let plain = engine.match_things(&a, &a);
    /// let adjusted = engine.match_things_with_frequencies(&a, &a, &common);
    /// assert_eq!(plain.score, adjusted.score);
    /// assert!(adjusted.evidence.weight_bits < plain.evidence.weight_bits);
    /// ```
    #[must_use]
    pub fn match_things_with_frequencies(
        &self,
        thing1: &Thing,
        thing2: &Thing,
        frequencies: &dyn ValueFrequencies,
    ) -> MatchResult {
        // 1. Score every field independently into a breakdown.
        let breakdown = self.calculate_breakdown(thing1, thing2);
        // 2. Fold the breakdown into one renormalised weighted score.
        let score = self.calculate_weighted_score(&breakdown);
        let above_threshold = score >= self.config.match_threshold;
        // Under strict mode, `is_match` ALSO requires a deterministic match.
        // This makes strict mode a conjunction: a high fuzzy score alone is
        // never enough, there must be a hard identity signal (shared id /
        // sameAs / url) to back it up.
        let is_match = if self.config.strict_mode {
            above_threshold && self.deterministic_match(thing1, thing2)
        } else {
            above_threshold
        };
        // Confidence is a coarse band on the raw score, independent of the
        // configured threshold (see [`Confidence`]).
        let confidence = Confidence::from_score(score);
        // Evidence sits beside the score and never changes it (spec §5.12).
        let evidence = crate::evidence::compute(
            &breakdown,
            thing1,
            thing2,
            is_match,
            self.config.proof_bits,
            frequencies,
        );

        MatchResult {
            score,
            is_match,
            confidence,
            breakdown,
            evidence,
        }
    }

    /// Score a single query against many candidates. Returns one
    /// [`MatchResult`] per candidate, in the same order as the input slice.
    ///
    /// The engine is immutable and `Send + Sync`, so call-sites that want
    /// parallel evaluation can wrap the call in `rayon::par_iter` or similar
    /// without further changes to this crate.
    ///
    /// # Examples
    ///
    /// ```
    /// use thing_matcher::{MatchingEngine, Thing};
    ///
    /// let query = Thing::builder().name("Eiffel Tower").build();
    /// let candidates = vec![
    ///     Thing::builder().name("Eiffel Tower").build(),
    ///     Thing::builder().name("Big Ben").build(),
    /// ];
    ///
    /// let engine = MatchingEngine::default_config();
    /// let results = engine.match_one_to_many(&query, &candidates);
    /// assert_eq!(results.len(), 2);
    /// assert!(results[0].is_match);
    /// assert!(!results[1].is_match);
    /// ```
    ///
    /// Empty candidates yield an empty result:
    ///
    /// ```
    /// # use thing_matcher::{MatchingEngine, Thing};
    /// let q = Thing::builder().name("Solo").build();
    /// let r = MatchingEngine::default_config().match_one_to_many(&q, &[]);
    /// assert!(r.is_empty());
    /// ```
    #[must_use]
    pub fn match_one_to_many(&self, query: &Thing, candidates: &[Thing]) -> Vec<MatchResult> {
        candidates
            .iter()
            .map(|c| self.match_things(query, c))
            .collect()
    }

    /// Score and rank: return `(original_index, MatchResult)` tuples
    /// sorted by descending score. Ties are broken by ascending original
    /// index, so the result is deterministic.
    ///
    /// # Examples
    ///
    /// ```
    /// use thing_matcher::{MatchingEngine, Thing};
    ///
    /// let query = Thing::builder().name("Eiffel Tower").build();
    /// let candidates = vec![
    ///     Thing::builder().name("Big Ben").build(),                 // index 0
    ///     Thing::builder().name("Eiffel Tower").build(),            // index 1 — best match
    ///     Thing::builder().name("Statue of Liberty").build(),       // index 2
    /// ];
    ///
    /// let ranked = MatchingEngine::default_config().rank_one_to_many(&query, &candidates);
    /// assert_eq!(ranked.len(), 3);
    /// assert_eq!(ranked[0].0, 1);
    /// assert!(ranked[0].1.score >= ranked[1].1.score);
    /// assert!(ranked[1].1.score >= ranked[2].1.score);
    /// ```
    #[must_use]
    pub fn rank_one_to_many(
        &self,
        query: &Thing,
        candidates: &[Thing],
    ) -> Vec<(usize, MatchResult)> {
        let mut indexed: Vec<(usize, MatchResult)> = self
            .match_one_to_many(query, candidates)
            .into_iter()
            .enumerate()
            .collect();
        indexed.sort_by(|a, b| {
            b.1.score
                .partial_cmp(&a.1.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        indexed
    }

    /// Compare two things deterministically and return a single boolean.
    ///
    /// Returns `true` iff any of the following hold:
    ///
    /// - the things share any `(property_id, value)` pair in their
    ///   `identifiers` lists;
    /// - the things share any `sameAs` URL after URL normalisation;
    /// - both have a `url` that normalises to the same string.
    ///
    /// ```
    /// use thing_matcher::{Identifier, MatchingEngine, Thing};
    ///
    /// let id = Identifier::new("wikidata", "Q243").unwrap();
    /// let a = Thing::builder().name("Eiffel Tower").add_identifier(id.clone()).build();
    /// let b = Thing::builder().name("Tour Eiffel").add_identifier(id).build();
    /// assert!(MatchingEngine::default_config().deterministic_match(&a, &b));
    /// ```
    #[must_use]
    pub fn deterministic_match(&self, thing1: &Thing, thing2: &Thing) -> bool {
        if shares_identifier(thing1, thing2) {
            return true;
        }
        if shares_same_as(thing1, thing2) {
            return true;
        }
        same_canonical_url(thing1, thing2)
    }

    /// Score every field of the two things into a [`MatchBreakdown`].
    ///
    /// Each field is scored by a dedicated helper that returns `None` when
    /// the field is absent on one or both sides; those `None`s are what let
    /// [`Self::calculate_weighted_score`] skip non-participating fields. The
    /// phonetic score is computed only when `use_phonetic_matching` is on,
    /// because it is purely an additive bonus.
    fn calculate_breakdown(&self, thing1: &Thing, thing2: &Thing) -> MatchBreakdown {
        MatchBreakdown {
            name_score: self.score_name(thing1, thing2),
            // Skip the phonetic pass entirely unless the config opts in —
            // it only ever adds a small bonus, never removes signal.
            name_phonetic_score: if self.config.use_phonetic_matching {
                score_phonetic_names(thing1, thing2)
            } else {
                None
            },
            description_score: score_text(thing1.description.as_ref(), thing2.description.as_ref()),
            disambiguating_description_score: score_text(
                thing1.disambiguating_description.as_ref(),
                thing2.disambiguating_description.as_ref(),
            ),
            identifiers_score: score_identifiers(thing1, thing2),
            url_score: score_url(thing1.url.as_ref(), thing2.url.as_ref()),
            same_as_score: score_url_set(&thing1.same_as, &thing2.same_as),
            image_score: score_url(thing1.image.as_ref(), thing2.image.as_ref()),
            main_entity_of_page_score: score_url(
                thing1.main_entity_of_page.as_ref(),
                thing2.main_entity_of_page.as_ref(),
            ),
            additional_types_score: score_url_set(
                &thing1.additional_types,
                &thing2.additional_types,
            ),
            relationships_score: score_relationships(&thing1.relationships, &thing2.relationships),
            tags_score: score_tags(&thing1.tags, &thing2.tags),
        }
    }

    /// Fold a [`MatchBreakdown`] into a single score in `[0.0, 1.0]`.
    ///
    /// The score is a *weight-renormalised* sum: each participating field
    /// contributes `score * weight`, and the running total is divided by the
    /// sum of *participating* weights. Fields that scored `None` (absent on
    /// one side) contribute neither to the numerator nor the denominator, so
    /// missing data neither rewards nor penalises — it is simply ignored.
    /// When no field participates at all, the score is `0.0`.
    fn calculate_weighted_score(&self, breakdown: &MatchBreakdown) -> f64 {
        let mut total_weight = 0.0;
        let mut weighted_sum = 0.0;

        // Closure that accumulates one optional component. A `None` score is
        // skipped so it does not enter the renormalisation denominator.
        let mut add = |score: Option<f64>, weight: f64| {
            if let Some(s) = score {
                weighted_sum += s * weight;
                total_weight += weight;
            }
        };

        add(breakdown.name_score, self.config.name_weight);
        add(breakdown.description_score, self.config.description_weight);
        add(
            breakdown.disambiguating_description_score,
            self.config.disambiguating_description_weight,
        );
        add(breakdown.identifiers_score, self.config.identifiers_weight);
        add(breakdown.url_score, self.config.url_weight);
        add(breakdown.same_as_score, self.config.same_as_weight);
        add(breakdown.image_score, self.config.image_weight);
        add(
            breakdown.main_entity_of_page_score,
            self.config.main_entity_of_page_weight,
        );
        add(
            breakdown.additional_types_score,
            self.config.additional_types_weight,
        );
        add(
            breakdown.relationships_score,
            self.config.relationships_weight,
        );
        add(breakdown.tags_score, self.config.tags_weight);

        // Phonetic match is a bonus only — never lowers the score. The
        // `> 0.9` gate means it fires only on a near-certain Soundex match
        // (in practice the phonetic helper returns exactly `1.0` or `0.0`).
        // The bonus weight is a deliberately small `0.05`: it nudges
        // homophone pairs (e.g. "Stephen"/"Steven") up without ever
        // dominating the name / identifier / url signals.
        if let Some(score) = breakdown.name_phonetic_score
            && score > 0.9
        {
            weighted_sum += score * 0.05;
            total_weight += 0.05;
        }

        // Renormalise. Guard against divide-by-zero when no field
        // participated (e.g. two things with no overlapping populated
        // fields) by returning `0.0`.
        if total_weight > 0.0 {
            weighted_sum / total_weight
        } else {
            0.0
        }
    }

    /// Best name similarity across the cartesian product of both things'
    /// names (primary `name` plus `alternate_names`).
    ///
    /// Taking the *best* pair lets a primary name on one side match an
    /// alternate name on the other (e.g. "Big Ben" vs the alternate of
    /// "Elizabeth Tower"). Returns `None` when either side has no usable
    /// name, so the field is skipped rather than scored zero.
    fn score_name(&self, thing1: &Thing, thing2: &Thing) -> Option<f64> {
        let names1 = collect_names(thing1);
        let names2 = collect_names(thing2);
        if names1.is_empty() || names2.is_empty() {
            return None;
        }
        // Seed with -inf so the first real pair always wins the `>` test.
        let mut best = f64::NEG_INFINITY;
        for n1 in &names1 {
            for n2 in &names2 {
                let s = self.score_name_pair(n1, n2);
                if s > best {
                    best = s;
                }
            }
        }
        Some(best)
    }

    /// Score one name against another using the configured algorithm,
    /// after normalising both with [`Normalizer::normalize_name`].
    ///
    /// Normalising first means the similarity is computed on diacritic- and
    /// punctuation-stripped, lowercased forms, so cosmetic differences do
    /// not depress the score.
    fn score_name_pair(&self, name1: &str, name2: &str) -> f64 {
        let norm1 = Normalizer::normalize_name(name1);
        let norm2 = Normalizer::normalize_name(name2);
        match self.config.name_algorithm {
            SimilarityAlgorithm::JaroWinkler => Scorer::jaro_winkler_similarity(&norm1, &norm2),
            SimilarityAlgorithm::Levenshtein => Scorer::levenshtein_similarity(&norm1, &norm2),
            SimilarityAlgorithm::Exact => Scorer::exact_match(&norm1, &norm2),
            SimilarityAlgorithm::Combined => Scorer::combined_similarity(&norm1, &norm2),
        }
    }
}

// ---- Free helpers ------------------------------------------------------

/// Collect a thing's primary name plus alternate names into a single vec
/// of references. Empty / whitespace-only strings are skipped.
fn collect_names(thing: &Thing) -> Vec<&String> {
    thing
        .name
        .iter()
        .chain(thing.alternate_names.iter())
        .filter(|s| !s.trim().is_empty())
        .collect()
}

/// Maximum Soundex match (`1.0` / `0.0`) across the cartesian product of
/// both things' names. `None` when either side has no usable names.
fn score_phonetic_names(thing1: &Thing, thing2: &Thing) -> Option<f64> {
    let names1 = collect_names(thing1);
    let names2 = collect_names(thing2);
    if names1.is_empty() || names2.is_empty() {
        return None;
    }
    let codes1: Vec<String> = names1
        .iter()
        .map(|n| Normalizer::phonetic_code(n))
        .collect();
    let codes2: Vec<String> = names2
        .iter()
        .map(|n| Normalizer::phonetic_code(n))
        .collect();
    let mut best = 0.0_f64;
    for c1 in &codes1 {
        for c2 in &codes2 {
            if !c1.is_empty() && c1 == c2 {
                best = 1.0;
            }
        }
    }
    Some(best)
}

/// `Combined` similarity over a pair of optional free-form text fields.
/// Returns `None` if either side is absent.
fn score_text(a: Option<&String>, b: Option<&String>) -> Option<f64> {
    let na = Normalizer::normalize_text(a?);
    let nb = Normalizer::normalize_text(b?);
    Some(Scorer::combined_similarity(&na, &nb))
}

/// Exact match over a pair of optional URL fields, compared after URL
/// normalisation. Returns `None` if either side is absent.
fn score_url(a: Option<&String>, b: Option<&String>) -> Option<f64> {
    let na = Normalizer::normalize_url(a?);
    let nb = Normalizer::normalize_url(b?);
    Some(Scorer::exact_match(&na, &nb))
}

/// Jaccard set similarity over two URL lists. Returns `None` only if both
/// sides are empty; an empty-against-non-empty pair scores `0.0`.
fn score_url_set(a: &[String], b: &[String]) -> Option<f64> {
    if a.is_empty() && b.is_empty() {
        return None;
    }
    let na: Vec<String> = a.iter().map(|s| Normalizer::normalize_url(s)).collect();
    let nb: Vec<String> = b.iter().map(|s| Normalizer::normalize_url(s)).collect();
    Some(Scorer::jaccard_set_similarity(&na, &nb))
}

/// `Some(1.0)` if any `(property_id, value)` pair is shared, `Some(0.0)`
/// if both lists are non-empty but no pair is shared, `None` if either
/// list is empty.
fn score_identifiers(thing1: &Thing, thing2: &Thing) -> Option<f64> {
    if thing1.identifiers.is_empty() || thing2.identifiers.is_empty() {
        return None;
    }
    Some(if shares_identifier(thing1, thing2) {
        1.0
    } else {
        0.0
    })
}

/// `true` iff the two things share at least one identical `Identifier`.
///
/// Identifier equality is scheme-scoped (both `property_id` and `value`
/// must match), so this never produces a cross-scheme false positive. Uses
/// nested loops rather than a set because identifier lists are tiny in
/// practice. Empty on either side trivially returns `false`.
///
/// An `Identifier` whose trimmed `property_id` or `value` is empty is
/// never identity evidence, however it was constructed. `Identifier::new`
/// already refuses to build one (see its doc comment), but `Identifier`
/// is not `#[non_exhaustive]` and both fields are `pub` with
/// `#[derive(Deserialize)]`, so a struct literal or `serde_json`
/// deserialization of untrusted input bypasses that guard entirely.
/// Without this check, two things each carrying one such id — say both
/// from a JSON payload with an empty `value` — would spuriously satisfy
/// `id1 == id2` and trip `deterministic_match`, the same false-identity
/// class `shares_same_as` already guards against for `same_as` entries.
fn shares_identifier(thing1: &Thing, thing2: &Thing) -> bool {
    if thing1.identifiers.is_empty() || thing2.identifiers.is_empty() {
        return false;
    }
    let is_degenerate =
        |id: &Identifier| id.property_id.trim().is_empty() || id.value.trim().is_empty();
    for id1 in &thing1.identifiers {
        if is_degenerate(id1) {
            continue;
        }
        for id2 in &thing2.identifiers {
            if is_degenerate(id2) {
                continue;
            }
            if id1 == id2 {
                return true;
            }
        }
    }
    false
}

/// `true` iff the two things share at least one `sameAs` URL after URL
/// normalisation.
///
/// One side is collected into a `BTreeSet` of normalised URLs so the other
/// side can be probed in `O(log n)` lookups; the set is deterministic.
/// Empty on either side trivially returns `false`. Entries whose normalised
/// form is empty (blank or fragment-only values such as `"   "` or `"#x"`)
/// are skipped, so two records that share only such a degenerate value do
/// not spuriously match.
fn shares_same_as(thing1: &Thing, thing2: &Thing) -> bool {
    if thing1.same_as.is_empty() || thing2.same_as.is_empty() {
        return false;
    }
    let set1: std::collections::BTreeSet<String> = thing1
        .same_as
        .iter()
        .map(|s| Normalizer::normalize_url(s))
        .filter(|s| !s.is_empty())
        .collect();
    for s in &thing2.same_as {
        let norm = Normalizer::normalize_url(s);
        if !norm.is_empty() && set1.contains(&norm) {
            return true;
        }
    }
    false
}

/// Score a pair of relationship-reference lists for the probabilistic
/// breakdown: typed-set **Jaccard** over `(relation, thing_id)` pairs —
/// `|A ∩ B| / |A ∪ B|` — so a `Contains` reference only agrees with a
/// `Contains` reference to the **same** thing. Returns `None` if either
/// side has no relationships recorded at all (the field is irrelevant
/// for this pair, not evidence of non-match). See spec §5.9.1 / §6.6.
fn score_relationships(a: &[RelationshipRef], b: &[RelationshipRef]) -> Option<f64> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let set_a: HashSet<(RelationKind, &str)> = a
        .iter()
        .map(|r| (r.relation, r.thing_id.as_str()))
        .collect();
    let set_b: HashSet<(RelationKind, &str)> = b
        .iter()
        .map(|r| (r.relation, r.thing_id.as_str()))
        .collect();
    Some(jaccard(&set_a, &set_b))
}

/// Score a pair of tag lists for the probabilistic breakdown: set
/// **Jaccard** over the case-insensitively normalised tag sets —
/// `|A ∩ B| / |A ∪ B|`. Normalisation happens here, at scoring time,
/// consistent with the crate's normalise-at-match-time convention for
/// names / URLs — [`crate::Thing::tags`] stores tags exactly as
/// provided. Returns `None` if either side has no tags recorded at all.
/// See spec §5.9.2 / §6.8.
fn score_tags(a: &[String], b: &[String]) -> Option<f64> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let set_a: HashSet<String> = a.iter().map(|t| t.to_lowercase()).collect();
    let set_b: HashSet<String> = b.iter().map(|t| t.to_lowercase()).collect();
    Some(jaccard(&set_a, &set_b))
}

/// Jaccard index `|A ∩ B| / |A ∪ B|` over two hash sets. Callers are
/// required to have already checked both inputs are non-empty (see
/// [`score_relationships`] / [`score_tags`]), so the union here is never
/// zero-sized.
///
/// Set sizes in practice are small (a thing's relationship or tag list),
/// so the `usize` counts are routed through `u32` (exact, lint-free
/// `u32 -> f64`) rather than a direct `usize -> f64` cast;
/// `unwrap_or(u32::MAX)` is a non-panicking saturating fallback for a
/// pathologically large set rather than a realistic code path.
fn jaccard<T: Eq + std::hash::Hash>(a: &HashSet<T>, b: &HashSet<T>) -> f64 {
    let intersection = u32::try_from(a.intersection(b).count()).unwrap_or(u32::MAX);
    let union = u32::try_from(a.union(b).count()).unwrap_or(u32::MAX);
    f64::from(intersection) / f64::from(union)
}

/// `true` iff both things have a `url` and the two normalise to the same
/// non-empty canonical string. A thing missing its `url` can never
/// canonical-URL-match. A `url` whose normalised form is empty (blank or
/// fragment-only, e.g. `"   "` or `"#top"`) is treated as no signal, so two
/// unrelated things sharing only such a degenerate value do not match.
fn same_canonical_url(thing1: &Thing, thing2: &Thing) -> bool {
    // Both URLs must be present; otherwise there is nothing to compare.
    let (Some(u1), Some(u2)) = (thing1.url.as_ref(), thing2.url.as_ref()) else {
        return false;
    };
    let n1 = Normalizer::normalize_url(u1);
    // A value that normalises to empty carries no identity; never match on it.
    if n1.is_empty() {
        return false;
    }
    n1 == Normalizer::normalize_url(u2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Identifier;

    /// Exact float equality is brittle, so tests compare against an epsilon.
    /// Scores here are deterministic sentinels (e.g. `0.0`); `f64::EPSILON`
    /// is tight enough to pin them.
    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < f64::EPSILON
    }

    // ---------- edge branches ----------

    /// A degenerate id on the second side is skipped, so a real shared id
    /// further along still matches (SEC-M2).
    #[test]
    fn degenerate_id_on_the_other_side_is_skipped() {
        let id = |v: &str| Identifier {
            property_id: "isbn".into(),
            value: v.into(),
        };
        let engine = MatchingEngine::default_config();
        let a = Thing::builder().add_identifier(id("9780141439518")).build();
        let b = Thing::builder()
            .identifiers(vec![id("  "), id("9780141439518")])
            .build();
        assert!(engine.deterministic_match(&a, &b));
        let c = Thing::builder().identifiers(vec![id("  ")]).build();
        assert!(!engine.deterministic_match(&a, &c));
    }

    /// Every name algorithm agrees on identical names, and `Exact` gives no
    /// partial credit.
    #[test]
    fn each_name_algorithm_scores_names() {
        for algorithm in [
            SimilarityAlgorithm::JaroWinkler,
            SimilarityAlgorithm::Levenshtein,
            SimilarityAlgorithm::Exact,
            SimilarityAlgorithm::Combined,
        ] {
            let engine = MatchingEngine::new(MatchConfig {
                name_algorithm: algorithm,
                ..MatchConfig::default()
            });
            assert!(approx_eq(
                engine.score_name_pair("Rosetta Stone", "rosetta stone"),
                1.0
            ));
            let near = engine.score_name_pair("Rosetta Stone", "Rosetta Stones");
            if matches!(algorithm, SimilarityAlgorithm::Exact) {
                assert!(near.abs() < f64::EPSILON, "exact gives no partial credit");
            } else {
                assert!(near > 0.5 && near < 1.0, "{algorithm:?} scored {near}");
            }
        }
    }

    /// With phonetic matching on, a thing with no name has no phonetic
    /// score rather than a zero one.
    #[test]
    fn phonetic_score_is_absent_without_names() {
        let engine = MatchingEngine::new(MatchConfig {
            use_phonetic_matching: true,
            ..MatchConfig::default()
        });
        let named = Thing::builder().name("Rosetta Stone").build();
        let unnamed = Thing::builder().build();
        let r = engine.match_things(&named, &unnamed);
        assert!(r.breakdown.name_phonetic_score.is_none());
    }

    /// A `MatchResult` serialised before `confidence` existed reads back as
    /// `Low`, flagged for re-scoring rather than trusted.
    #[test]
    fn legacy_result_without_confidence_reads_as_low() {
        let engine = MatchingEngine::default_config();
        let t = Thing::builder().name("Rosetta Stone").build();
        let mut json = serde_json::to_value(engine.match_things(&t, &t)).expect("serialises");
        json.as_object_mut().expect("object").remove("confidence");
        let back: MatchResult = serde_json::from_value(json).expect("deserialises");
        assert_eq!(back.confidence, Confidence::Low);
    }

    // ---------- MatchConfig presets ----------

    /// Pins the default preset: threshold `0.80` and strict mode off.
    #[test]
    fn config_default_values() {
        let c = MatchConfig::default();
        assert!((c.match_threshold - 0.80).abs() < 1e-9);
        assert!(!c.strict_mode);
    }

    /// Pins the strict preset: threshold raised to `0.95` and the
    /// deterministic-enforcement flag set.
    #[test]
    fn config_strict_raises_threshold_and_sets_flag() {
        let c = MatchConfig::strict();
        assert!((c.match_threshold - 0.95).abs() < 1e-9);
        assert!(c.strict_mode);
    }

    /// Pins the lenient preset: threshold lowered to `0.65` and phonetic
    /// matching enabled.
    #[test]
    fn config_lenient_lowers_threshold() {
        let c = MatchConfig::lenient();
        assert!((c.match_threshold - 0.65).abs() < 1e-9);
        assert!(c.use_phonetic_matching);
    }

    /// Pins the default `relationships_weight` / `tags_weight`.
    #[test]
    fn config_default_relationships_and_tags_weight_is_005() {
        let c = MatchConfig::default();
        assert!((c.relationships_weight - 0.05).abs() < 1e-9);
        assert!((c.tags_weight - 0.05).abs() < 1e-9);
    }

    // ---------- relationships & tags (T-PRO-H7) ----------

    #[test]
    fn score_relationships_identical_sets_scores_one() {
        let a = vec![RelationshipRef::new(RelationKind::Contains, "t1").unwrap()];
        let b = a.clone();
        assert_eq!(score_relationships(&a, &b), Some(1.0));
    }

    #[test]
    fn score_relationships_disjoint_sets_scores_zero() {
        let a = vec![RelationshipRef::new(RelationKind::Contains, "t1").unwrap()];
        let b = vec![RelationshipRef::new(RelationKind::ContainedIn, "t1").unwrap()];
        // Same thing id, different relation kind: not the same pair.
        assert_eq!(score_relationships(&a, &b), Some(0.0));
    }

    #[test]
    fn score_relationships_partial_overlap_scores_jaccard_ratio() {
        let a = vec![
            RelationshipRef::new(RelationKind::Contains, "t1").unwrap(),
            RelationshipRef::new(RelationKind::SubPart, "t2").unwrap(),
        ];
        let b = vec![
            RelationshipRef::new(RelationKind::Contains, "t1").unwrap(),
            RelationshipRef::new(RelationKind::SubPart, "t3").unwrap(),
        ];
        // intersection = {(Contains, t1)} = 1; union = 3.
        let score = score_relationships(&a, &b).unwrap();
        assert!(approx_eq(score, 1.0 / 3.0));
    }

    #[test]
    fn score_relationships_empty_either_side_is_none() {
        let empty: Vec<RelationshipRef> = vec![];
        let some = vec![RelationshipRef::new(RelationKind::Contains, "t1").unwrap()];
        assert_eq!(score_relationships(&empty, &some), None);
        assert_eq!(score_relationships(&some, &empty), None);
        assert_eq!(score_relationships(&empty, &empty), None);
    }

    #[test]
    fn score_tags_case_insensitive_identical_scores_one() {
        let a = vec!["Landmark".to_string(), "Unesco".to_string()];
        let b = vec!["landmark".to_string(), "unesco".to_string()];
        assert_eq!(score_tags(&a, &b), Some(1.0));
    }

    #[test]
    fn score_tags_disjoint_sets_scores_zero() {
        let a = vec!["landmark".to_string()];
        let b = vec!["museum".to_string()];
        assert_eq!(score_tags(&a, &b), Some(0.0));
    }

    #[test]
    fn score_tags_partial_overlap_scores_jaccard_ratio() {
        let a = vec!["landmark".to_string(), "unesco".to_string()];
        let b = vec!["Landmark".to_string(), "museum".to_string()];
        // intersection = {"landmark"} = 1; union = {"landmark", "unesco", "museum"} = 3.
        let score = score_tags(&a, &b).unwrap();
        assert!(approx_eq(score, 1.0 / 3.0));
    }

    #[test]
    fn score_tags_empty_either_side_is_none() {
        let empty: Vec<String> = vec![];
        let some = vec!["landmark".to_string()];
        assert_eq!(score_tags(&empty, &some), None);
        assert_eq!(score_tags(&some, &empty), None);
        assert_eq!(score_tags(&empty, &empty), None);
    }

    #[test]
    fn relationships_and_tags_absent_do_not_enter_the_weighted_average() {
        // Renormalisation sanity check: with neither field populated on
        // either side, `relationships_score`/`tags_score` are `None` and
        // neither weight enters the denominator — an exact name match
        // still scores a clean 1.0, not diluted by two "missing"
        // components treated as zero.
        let engine = MatchingEngine::default_config();
        let a = Thing::builder().name("Eiffel Tower").build();
        let b = a.clone();
        let result = engine.match_things(&a, &b);
        assert_eq!(result.breakdown.relationships_score, None);
        assert_eq!(result.breakdown.tags_score, None);
        assert!(approx_eq(result.score, 1.0));
    }

    #[test]
    fn relationships_and_tags_participate_when_present_and_agree() {
        let engine = MatchingEngine::default_config();
        let rel = RelationshipRef::new(RelationKind::Contains, "thing-42").unwrap();
        let a = Thing::builder()
            .name("Eiffel Tower")
            .add_relationship(rel.clone())
            .add_tag("landmark")
            .build();
        let b = Thing::builder()
            .name("Eiffel Tower")
            .add_relationship(rel)
            .add_tag("Landmark")
            .build();
        let result = engine.match_things(&a, &b);
        assert_eq!(result.breakdown.relationships_score, Some(1.0));
        assert_eq!(result.breakdown.tags_score, Some(1.0));
        assert!(approx_eq(result.score, 1.0));
    }

    #[test]
    fn relationships_and_tags_disagreement_pulls_score_down_but_stays_bounded() {
        // Both sides carry data (so the components participate) but
        // disagree entirely: the weighted-average renormalisation must
        // still land in [0.0, 1.0], and a strong name+description+url
        // match should outweigh two small (0.05 default) supporting-
        // signal misses. (Name alone, at the default `name_weight =
        // 0.30` with no phonetic bonus — `use_phonetic_matching` is
        // `false` by default — would land at `0.30 / 0.40 = 0.75`,
        // *below* the default `0.80` threshold; description + url push
        // the participating weight up so the assertion below is
        // meaningful rather than accidentally true.)
        let engine = MatchingEngine::default_config();
        let a = Thing::builder()
            .name("Eiffel Tower")
            .description("Iron tower in Paris.")
            .url("https://example.org/eiffel")
            .add_relationship(RelationshipRef::new(RelationKind::Contains, "t1").unwrap())
            .add_tag("landmark")
            .build();
        let b = Thing::builder()
            .name("Eiffel Tower")
            .description("Iron tower in Paris.")
            .url("https://example.org/eiffel")
            .add_relationship(RelationshipRef::new(RelationKind::Contains, "t2").unwrap())
            .add_tag("museum")
            .build();
        let result = engine.match_things(&a, &b);
        assert_eq!(result.breakdown.relationships_score, Some(0.0));
        assert_eq!(result.breakdown.tags_score, Some(0.0));
        assert!((0.0..=1.0).contains(&result.score));
        assert!(result.score < 1.0);
        assert!(
            result.is_match,
            "strong name+description+url match should still clear the default 0.80 threshold: {}",
            result.score
        );
    }

    // ---------- MatchConfig serde ----------

    /// Pins that a default `MatchConfig` survives a JSON round-trip without
    /// value drift on the key weights / algorithm / flag.
    #[test]
    fn config_default_round_trips_through_json() {
        let cfg = MatchConfig::default();
        let json = serde_json::to_string(&cfg).expect("serialise");
        let back: MatchConfig = serde_json::from_str(&json).expect("deserialise");
        assert!((cfg.match_threshold - back.match_threshold).abs() < 1e-12);
        assert!((cfg.name_weight - back.name_weight).abs() < 1e-12);
        assert!((cfg.identifiers_weight - back.identifiers_weight).abs() < 1e-12);
        assert!(matches!(back.name_algorithm, SimilarityAlgorithm::Combined));
        assert_eq!(cfg.strict_mode, back.strict_mode);
    }

    /// Pins the `#[serde(default)]` behaviour: a partial JSON config fills
    /// every omitted field from `Default` (here the name algorithm).
    #[test]
    fn config_partial_json_fills_missing_fields_from_default() {
        let partial = r#"{"match_threshold": 0.80, "name_weight": 0.5}"#;
        let cfg: MatchConfig = serde_json::from_str(partial).expect("partial json");
        assert!((cfg.match_threshold - 0.80).abs() < 1e-12);
        assert!((cfg.name_weight - 0.5).abs() < 1e-12);
        assert!(matches!(cfg.name_algorithm, SimilarityAlgorithm::Combined));
    }

    // ---------- probabilistic match ----------

    /// Pins that a thing matched against its own clone is a high-scoring
    /// match (the trivial perfect case).
    #[test]
    fn exact_clone_is_a_match() {
        let t = Thing::builder()
            .name("Eiffel Tower")
            .url("https://www.toureiffel.paris/")
            .build();
        let result = MatchingEngine::default_config().match_things(&t, &t.clone());
        assert!(result.is_match);
        assert!(result.score > 0.95);
    }

    /// Pins the best-of-cartesian-product rule: a primary name on one side
    /// matching an alternate name on the other yields a near-`1.0` score.
    #[test]
    fn name_match_takes_best_of_cartesian_product() {
        let t1 = Thing::builder().name("Eiffel Tower").build();
        let t2 = Thing::builder()
            .name("La Tour Eiffel")
            .add_alternate_name("Eiffel Tower")
            .build();
        let r = MatchingEngine::default_config().match_things(&t1, &t2);
        let s = r.breakdown.name_score.expect("scored");
        assert!(
            s > 0.99,
            "best-of cartesian product should pick exact match: {s}"
        );
    }

    /// Pins that two clearly different things fall below the threshold and
    /// score low.
    #[test]
    fn unrelated_things_do_not_match() {
        let a = Thing::builder().name("Eiffel Tower").build();
        let b = Thing::builder().name("Sydney Opera House").build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert!(!r.is_match);
        assert!(r.score < 0.5);
    }

    /// Pins the no-participating-field case: when the two things populate
    /// disjoint fields, `total_weight` is zero and the score is `0.0`.
    #[test]
    fn no_overlapping_fields_returns_zero_score() {
        let a = Thing::builder().description("foo").build();
        let b = Thing::builder()
            .add_same_as("https://example.org/x")
            .build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert!(approx_eq(r.score, 0.0));
    }

    // ---------- description / disambiguating_description ----------

    /// Pins that identical descriptions score near `1.0`.
    #[test]
    fn description_identical_scores_one() {
        let t1 = Thing::builder()
            .name("X")
            .description("Iron tower in Paris.")
            .build();
        let t2 = Thing::builder()
            .name("X")
            .description("Iron tower in Paris.")
            .build();
        let r = MatchingEngine::default_config().match_things(&t1, &t2);
        assert!(r.breakdown.description_score.unwrap() > 0.99);
    }

    /// Pins that an absent description on one side yields `None` (skipped),
    /// not a zero penalty.
    #[test]
    fn description_score_none_when_either_missing() {
        let t1 = Thing::builder()
            .name("X")
            .description("Iron tower in Paris.")
            .build();
        let t2 = Thing::builder().name("X").build();
        let r = MatchingEngine::default_config().match_things(&t1, &t2);
        assert!(r.breakdown.description_score.is_none());
    }

    // ---------- identifiers ----------

    /// Pins that a shared `(property_id, value)` identifier scores `1.0`.
    #[test]
    fn identifiers_shared_scores_one() {
        let id = Identifier::new("wikidata", "Q243").unwrap();
        let a = Thing::builder()
            .name("X")
            .add_identifier(id.clone())
            .build();
        let b = Thing::builder().name("X").add_identifier(id).build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert_eq!(r.breakdown.identifiers_score, Some(1.0));
    }

    /// Pins that the same value under different schemes does NOT match
    /// (`google:X` vs `wikidata:X` → `0.0`) — no cross-scheme collision.
    #[test]
    fn identifiers_property_scoped_no_cross_match() {
        let a = Thing::builder()
            .name("X")
            .add_identifier(Identifier::new("google", "X").unwrap())
            .build();
        let b = Thing::builder()
            .name("X")
            .add_identifier(Identifier::new("wikidata", "X").unwrap())
            .build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert_eq!(r.breakdown.identifiers_score, Some(0.0));
    }

    /// Pins that an empty identifier list on one side yields `None`, so the
    /// identifier field is skipped rather than scored zero.
    #[test]
    fn identifiers_none_when_either_side_empty() {
        let a = Thing::builder().name("X").build();
        let b = Thing::builder()
            .name("X")
            .add_identifier(Identifier::new("wikidata", "Q1").unwrap())
            .build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert!(r.breakdown.identifiers_score.is_none());
    }

    // ---------- url ----------

    /// Pins that two URLs equal only after normalisation (case, trailing
    /// slash) still score `1.0`.
    #[test]
    fn url_normalised_equality_scores_one() {
        let a = Thing::builder()
            .name("X")
            .url("HTTPS://Example.ORG/")
            .build();
        let b = Thing::builder()
            .name("X")
            .url("https://example.org")
            .build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert_eq!(r.breakdown.url_score, Some(1.0));
    }

    /// Pins that distinct hosts score `0.0` (URLs are exact-match scored).
    #[test]
    fn url_mismatch_scores_zero() {
        let a = Thing::builder().name("X").url("https://a.org").build();
        let b = Thing::builder().name("X").url("https://b.org").build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert_eq!(r.breakdown.url_score, Some(0.0));
    }

    /// Pins that a missing URL on one side yields `None` (skipped).
    #[test]
    fn url_none_when_either_side_missing() {
        let a = Thing::builder().name("X").url("https://a.org").build();
        let b = Thing::builder().name("X").build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert!(r.breakdown.url_score.is_none());
    }

    // ---------- sameAs / additional_types ----------

    /// Pins the Jaccard formula on `sameAs` sets: one shared URL out of
    /// three distinct → `1/3`.
    #[test]
    fn same_as_jaccard_partial_overlap() {
        let a = Thing::builder()
            .name("X")
            .add_same_as("https://example.org/a")
            .add_same_as("https://example.org/b")
            .build();
        let b = Thing::builder()
            .name("X")
            .add_same_as("https://example.org/b")
            .add_same_as("https://example.org/c")
            .build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        let s = r.breakdown.same_as_score.expect("scored");
        // intersection {b}, union {a,b,c} => 1/3
        assert!((s - 1.0_f64 / 3.0).abs() < 1e-9, "got {s}");
    }

    /// Pins that two empty `sameAs` lists yield `None` (both-empty set
    /// comparison is skipped, not scored `1.0`).
    #[test]
    fn same_as_none_when_both_empty() {
        let a = Thing::builder().name("X").build();
        let b = Thing::builder().name("X").build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert!(r.breakdown.same_as_score.is_none());
    }

    /// Pins that fully overlapping `additionalType` sets score `1.0`.
    #[test]
    fn additional_types_jaccard_full_overlap() {
        let a = Thing::builder()
            .name("X")
            .add_additional_type("https://schema.org/Landmark")
            .build();
        let b = Thing::builder()
            .name("X")
            .add_additional_type("https://schema.org/Landmark")
            .build();
        let r = MatchingEngine::default_config().match_things(&a, &b);
        assert_eq!(r.breakdown.additional_types_score, Some(1.0));
    }

    // ---------- deterministic match ----------

    /// Pins that a shared identifier alone triggers a deterministic match,
    /// even when the names are completely different.
    #[test]
    fn deterministic_via_shared_identifier() {
        let id = Identifier::new("wikidata", "Q243").unwrap();
        let a = Thing::builder()
            .name("Eiffel Tower")
            .add_identifier(id.clone())
            .build();
        let b = Thing::builder()
            .name("Wholly Different")
            .add_identifier(id)
            .build();
        assert!(MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    // spec/10-open-questions.md OQ-F: `Identifier::new` refuses an empty
    // trimmed `property_id`/`value`, but `Identifier` is not
    // `#[non_exhaustive]` and both fields are `pub` with
    // `#[derive(Deserialize)]`, so a struct literal (or `serde_json`
    // deserialization of untrusted input) bypasses that guard entirely.
    // Two unrelated things each carrying one such degenerate id must
    // never spuriously match — this pins the fix.
    #[test]
    fn empty_value_identifier_never_matches_even_via_constructor_bypass() {
        let empty_id = Identifier {
            property_id: "sku".to_string(),
            value: String::new(),
        };
        let a = Thing::builder()
            .name("Eiffel Tower")
            .add_identifier(empty_id.clone())
            .build();
        let b = Thing::builder()
            .name("Wholly Different")
            .add_identifier(empty_id)
            .build();
        assert!(!MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    // Same bypass, but the empty side is `property_id` rather than `value`.
    #[test]
    fn empty_property_id_identifier_never_matches() {
        let empty_id = Identifier {
            property_id: String::new(),
            value: "Q243".to_string(),
        };
        let a = Thing::builder()
            .name("X")
            .add_identifier(empty_id.clone())
            .build();
        let b = Thing::builder().name("Y").add_identifier(empty_id).build();
        assert!(!MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    // Same bypass, but whitespace-only — `Identifier::new` treats a
    // trimmed-empty value as invalid, so the fix must too.
    #[test]
    fn whitespace_only_value_identifier_never_matches() {
        let ws_id = Identifier {
            property_id: "sku".to_string(),
            value: "   ".to_string(),
        };
        let a = Thing::builder()
            .name("X")
            .add_identifier(ws_id.clone())
            .build();
        let b = Thing::builder().name("Y").add_identifier(ws_id).build();
        assert!(!MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    /// Pins that a shared `sameAs` URL alone triggers a deterministic match.
    #[test]
    fn deterministic_via_shared_same_as() {
        let a = Thing::builder()
            .name("Eiffel Tower")
            .add_same_as("https://www.wikidata.org/wiki/Q243")
            .build();
        let b = Thing::builder()
            .name("Tour Eiffel")
            .add_same_as("https://www.wikidata.org/wiki/Q243")
            .build();
        assert!(MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    /// Pins that equal canonical URLs (after normalisation) alone trigger a
    /// deterministic match, even with different names.
    #[test]
    fn deterministic_via_shared_url() {
        let a = Thing::builder()
            .name("X")
            .url("https://example.org/")
            .build();
        let b = Thing::builder()
            .name("Y")
            .url("https://example.org")
            .build();
        assert!(MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    /// Pins that identical names with no shared identifier / sameAs / url do
    /// NOT count as a deterministic match — name alone is never a hard signal.
    #[test]
    fn deterministic_rejects_when_no_shared_identity_signal() {
        let a = Thing::builder().name("X").build();
        let b = Thing::builder().name("X").build();
        assert!(!MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    /// SEC-M2: a `url` that normalises to empty (blank or fragment-only) must
    /// not deterministically match two clearly-different things. Without the
    /// empty guard `"" == ""` would spuriously pin a 1.0 identity match.
    #[test]
    fn deterministic_rejects_empty_normalized_url() {
        let a = Thing::builder().name("Eiffel Tower").url("   ").build();
        let b = Thing::builder()
            .name("Pride and Prejudice")
            .url("#")
            .build();
        assert!(!MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    /// SEC-M2: a `sameAs` value that normalises to empty must not be shared
    /// evidence. Two unrelated things whose only common `sameAs` is a blank /
    /// fragment-only value must not deterministically match.
    #[test]
    fn deterministic_rejects_empty_normalized_same_as() {
        let a = Thing::builder().name("Big Ben").add_same_as("   ").build();
        let b = Thing::builder()
            .name("Pride and Prejudice")
            .add_same_as("#section")
            .build();
        assert!(!MatchingEngine::default_config().deterministic_match(&a, &b));
    }

    // ---------- strict_mode enforcement ----------

    /// Pins the strict-mode conjunction: even with a low threshold that the
    /// fuzzy score clears, `is_match` stays `false` without a deterministic
    /// signal. This is the core strict-mode safety property.
    #[test]
    fn strict_mode_requires_deterministic_for_is_match() {
        let cfg = MatchConfig {
            match_threshold: 0.40,
            strict_mode: true,
            ..MatchConfig::default()
        };
        let t1 = Thing::builder().name("Cafe Centrale").build();
        let t2 = Thing::builder().name("Cafe Central").build();
        let engine = MatchingEngine::new(cfg);
        let r = engine.match_things(&t1, &t2);
        assert!(r.score >= 0.40, "should clear threshold");
        // No shared identifier / sameAs / url → not deterministic
        assert!(!engine.deterministic_match(&t1, &t2));
        assert!(!r.is_match);
    }

    // ---------- batch APIs ----------

    /// Pins that scoring against an empty candidate slice returns an empty
    /// result vec (no panic, no spurious entry).
    #[test]
    fn match_one_to_many_empty_candidates_yields_empty_vec() {
        let engine = MatchingEngine::default_config();
        let q = Thing::builder().name("Solo").build();
        assert!(engine.match_one_to_many(&q, &[]).is_empty());
    }

    /// Pins that ranking returns candidates sorted by descending score, with
    /// the original index preserved (here the exact clone at index 1 ranks
    /// first).
    #[test]
    fn rank_one_to_many_sorts_by_score_descending() {
        let engine = MatchingEngine::default_config();
        let q = Thing::builder().name("Eiffel Tower").build();
        let candidates = vec![
            Thing::builder().name("Big Ben").build(),
            q.clone(),
            Thing::builder().name("Statue of Liberty").build(),
        ];
        let ranked = engine.rank_one_to_many(&q, &candidates);
        assert_eq!(ranked[0].0, 1);
        for w in ranked.windows(2) {
            assert!(w[0].1.score >= w[1].1.score);
        }
    }

    // ---------- Confidence ----------

    /// Pins the `Confidence` band boundaries: `0.90` and `0.75` are
    /// inclusive lower edges of High and Medium respectively.
    #[test]
    fn confidence_band_boundaries_are_inclusive_on_the_low_side() {
        assert_eq!(Confidence::from_score(0.90), Confidence::High);
        assert_eq!(Confidence::from_score(0.89), Confidence::Medium);
        assert_eq!(Confidence::from_score(0.75), Confidence::Medium);
        assert_eq!(Confidence::from_score(0.74), Confidence::Low);
    }

    // ---------- phonetic ----------

    /// Pins that with `use_phonetic_matching` off, the phonetic sub-score is
    /// `None` (the phonetic pass is skipped entirely).
    #[test]
    fn phonetic_score_none_when_off() {
        let t = Thing::builder().name("Stephen").build();
        let q = Thing::builder().name("Steven").build();
        let r = MatchingEngine::new(MatchConfig {
            use_phonetic_matching: false,
            ..MatchConfig::default()
        })
        .match_things(&t, &q);
        assert!(r.breakdown.name_phonetic_score.is_none());
    }

    /// Pins that with `use_phonetic_matching` on, the phonetic sub-score is
    /// populated (`Some`) for a homophone pair.
    #[test]
    fn phonetic_score_some_when_on() {
        let t = Thing::builder().name("Stephen").build();
        let q = Thing::builder().name("Steven").build();
        let r = MatchingEngine::new(MatchConfig {
            use_phonetic_matching: true,
            ..MatchConfig::default()
        })
        .match_things(&t, &q);
        assert!(r.breakdown.name_phonetic_score.is_some());
    }
}
