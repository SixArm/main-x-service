//! Screening **reach and timing** over one pathway's cohort (spec §13
//! T-15c). Pure: the controller loads the rows and renders; this module
//! counts and decides what may be shown.
//!
//! The rule it exists to keep is the coverage rule of time-based analysis,
//! restated: a low positive rate over a fifth of the cohort is not a low
//! positive rate. So an unscreened instance is in the denominator, every
//! figure comes with its denominator, and nothing is shown that a small
//! cell would let a reader subtract back to one person.
//!
//! **What is counted.** Each instance's *first* screen on the named
//! instrument, measured from its clock start. Later screens are not part of
//! "reach": a repeat score is a trajectory, which is T-15d's question.
//! **Not an assessment of anyone**: nothing here is per person.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;

use crate::instruments::Instrument;
use crate::suppression;

/// One instance's inputs.
#[derive(Debug, Clone, Copy)]
pub struct Input {
    /// The day the clock started: the anchor the time to screen is
    /// measured from.
    pub anchor: NaiveDate,
    /// The day and score of its earliest screen on the instrument, if any.
    pub first_screen: Option<(NaiveDate, f64)>,
}

/// The counts, before suppression is decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counts {
    /// Instances in the cohort: the denominator of reach.
    pub enrolled: usize,
    /// Instances whose first screen falls inside the window.
    pub screened: usize,
    /// `enrolled - screened`. Includes a screen outside the window.
    pub unscreened: usize,
    /// Screened instances whose first score is at or above the
    /// instrument's threshold. `None` when the instrument has no threshold.
    pub positive: Option<usize>,
    /// Screened instances below the threshold. `None` as above.
    pub negative: Option<usize>,
    /// Days from anchor to first screen, ascending, for the screened.
    pub days_to_first_screen: Vec<i64>,
}

/// Count one cohort. `within_days` bounds how late a first screen may be
/// and still count as reach; `None` counts any screen.
#[must_use]
pub fn count(inputs: &[Input], instrument: &Instrument, within_days: Option<i64>) -> Counts {
    let mut screened = 0usize;
    let mut positive = 0usize;
    let mut negative = 0usize;
    let mut days = Vec::new();
    for input in inputs {
        let Some((on, score)) = input.first_screen else {
            continue;
        };
        // A score dated before the clock started is treated as day zero:
        // it was taken, and a negative wait would only be noise.
        let waited = (on - input.anchor).num_days().max(0);
        if within_days.is_some_and(|limit| waited > limit) {
            continue;
        }
        screened += 1;
        days.push(waited);
        if let Some(threshold) = instrument.screen_at {
            if score >= threshold {
                positive += 1;
            } else {
                negative += 1;
            }
        }
    }
    days.sort_unstable();
    let thresholded = instrument.screen_at.is_some();
    Counts {
        enrolled: inputs.len(),
        screened,
        unscreened: inputs.len() - screened,
        positive: thresholded.then_some(positive),
        negative: thresholded.then_some(negative),
        days_to_first_screen: days,
    }
}

/// Whether the figures must be withheld, **all together**.
///
/// Reach and positive share are suppressed together when *either* is
/// small. Hiding only the small cell would leave it recoverable by
/// subtraction from the denominator and the other cells, so every cell
/// goes when any one is small: the cohort, the screened, the unscreened,
/// and (where the instrument has a threshold) the positive and negative.
#[must_use]
pub fn withheld(counts: &Counts, min_cell_count: usize) -> bool {
    let small = |n: usize| n > 0 && n < min_cell_count;
    small(counts.enrolled)
        || small(counts.screened)
        || small(counts.unscreened)
        || counts.positive.is_some_and(small)
        || counts.negative.is_some_and(small)
}

/// [`withheld`] against the deployment's configured floor.
#[must_use]
pub fn withheld_for_deployment(counts: &Counts) -> bool {
    withheld(counts, suppression::min_cell_count())
}

/// A share as a fraction, or `None` over an empty denominator.
#[must_use]
#[allow(clippy::cast_precision_loss)] // counts far below 2^52
pub fn share(part: usize, whole: usize) -> Option<f64> {
    (whole > 0).then_some(part as f64 / whole as f64)
}

// ---------------------------------------------------------------------
// T-15d: Screening run chart with Shewhart p-chart limits
// ---------------------------------------------------------------------

/// Uncontrolled before/after study-design label (always present on
/// T-15d run-chart responses).
pub const RUN_CHART_DESIGN: &str = "uncontrolled_before_after";

/// Warning attached when both response rate and positive share fall.
const ATTRITION_BIAS_NOTE: &str = "response rate and screen-positive share both fell versus the \
    previous period; non-response at follow-up is informative — do not read this as improvement";

/// Period bucketing for enrolment cohorts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodGranularity {
    /// Monthly cohorts (`YYYY-MM`).
    Month,
    /// Quarterly cohorts (`YYYY-Q1`..`YYYY-Q4`).
    Quarter,
}

impl PeriodGranularity {
    /// Parse `"month"` (default when absent) or `"quarter"`.
    ///
    /// # Errors
    ///
    /// A human-readable refusal for any other token.
    pub fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw {
            None | Some("month") => Ok(Self::Month),
            Some("quarter") => Ok(Self::Quarter),
            Some(other) => Err(format!(
                "unknown period `{other}` (expected `month` or `quarter`)"
            )),
        }
    }

    /// Canonical wire token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Quarter => "quarter",
        }
    }

    /// Period key for `date`.
    #[must_use]
    pub fn bucket(self, date: NaiveDate) -> String {
        match self {
            Self::Month => format!("{:04}-{:02}", date.year(), date.month()),
            Self::Quarter => {
                let q = (date.month() - 1) / 3 + 1;
                format!("{:04}-Q{q}", date.year())
            }
        }
    }
}

/// One instance's input to [`run_chart`].
#[derive(Debug, Clone, Copy)]
pub struct RunChartInput {
    /// Enrolment date determining which period cohort this instance joins.
    pub enrolled_on: NaiveDate,
    /// Follow-up numeric score on the instrument, or `None` when missing.
    pub score: Option<f64>,
}

/// One enrolment-period point on the T-15d run chart.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PeriodPoint {
    /// Period bucket label (`YYYY-MM` or `YYYY-Q#`).
    pub period: String,
    /// Whether this period's counts and rates are withheld for small cells.
    pub suppressed: bool,
    /// Suppression reason when withheld.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    /// Eligible instances enrolled in this period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eligible: Option<usize>,
    /// Instances with a recorded follow-up score (missing measures are never imputed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<usize>,
    /// Eligible instances without a follow-up score (`eligible - measured`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmeasured: Option<usize>,
    /// Measured instances at or above the instrument's screen threshold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub positive: Option<usize>,
    /// `measured / eligible`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_rate: Option<f64>,
    /// `positive / measured`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub positive_share: Option<f64>,
    /// Upper 3-sigma Shewhart p-chart limit, clamped to `1.0`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ucl: Option<f64>,
    /// Lower 3-sigma Shewhart p-chart limit, clamped to `0.0`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lcl: Option<f64>,
    /// Whether `positive_share` lies outside `[lcl, ucl]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub special_cause: Option<bool>,
    /// `true` when both `response_rate` and `positive_share` fell vs the previous unsuppressed period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attrition_bias_flag: Option<bool>,
    /// Human warning when `attrition_bias_flag` is `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attrition_note: Option<&'static str>,
}

/// Complete T-15d run-chart output.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunChart {
    /// Study-design label (`"uncontrolled_before_after"`).
    pub design: &'static str,
    /// Period granularity (`"month"` or `"quarter"`).
    pub granularity: &'static str,
    /// Pooled screen-positive share (`p_bar`) over **unsuppressed** periods only.
    pub center_line: Option<f64>,
    /// Chronological enrolment periods.
    pub periods: Vec<PeriodPoint>,
}

/// One side of a T-14f / enrolment-date split on the screening run chart.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SplitSide {
    /// Whether this side is suppressed (directly or by secondary suppression).
    pub suppressed: bool,
    /// Suppression reason when suppressed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    /// Total eligible instances on this side (when unsuppressed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eligible: Option<usize>,
    /// Measured instances on this side (when unsuppressed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<usize>,
    /// Unmeasured instances on this side (when unsuppressed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmeasured: Option<usize>,
    /// Positive screens on this side (when unsuppressed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub positive: Option<usize>,
    /// `measured / eligible` (when unsuppressed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_rate: Option<f64>,
    /// `positive / measured` (when unsuppressed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub positive_share: Option<f64>,
}

struct PeriodTotals {
    period: String,
    eligible: usize,
    measured: usize,
    positive: usize,
    suppressed: bool,
}

fn bucket_suppressed(
    eligible: usize,
    measured: usize,
    positive: usize,
    min_cell_count: usize,
) -> bool {
    let unmeasured = eligible - measured;
    let negative = measured - positive;
    let small = |n: usize| n > 0 && n < min_cell_count;
    small(eligible) || small(measured) || small(unmeasured) || small(positive) || small(negative)
}

fn tally_bucket(
    items: &[RunChartInput],
    threshold: f64,
    min_cell_count: usize,
) -> (usize, usize, usize, bool) {
    let eligible = items.len();
    let mut measured = 0usize;
    let mut positive = 0usize;
    for item in items {
        if let Some(score) = item.score {
            measured += 1;
            if score >= threshold {
                positive += 1;
            }
        }
    }
    let suppressed = bucket_suppressed(eligible, measured, positive, min_cell_count);
    (eligible, measured, positive, suppressed)
}

fn shewhart_limits(p_bar: f64, measured: usize) -> (f64, f64) {
    #[allow(clippy::cast_precision_loss)]
    let sigma = (p_bar * (1.0 - p_bar) / measured as f64).sqrt();
    let ucl = (p_bar + 3.0 * sigma).min(1.0);
    let lcl = (p_bar - 3.0 * sigma).max(0.0);
    (ucl, lcl)
}

fn render_split_side(items: &[RunChartInput], threshold: f64, force_suppress: bool) -> SplitSide {
    let eligible = items.len();
    let mut measured = 0usize;
    let mut positive = 0usize;
    for item in items {
        if let Some(score) = item.score {
            measured += 1;
            if score >= threshold {
                positive += 1;
            }
        }
    }
    if force_suppress {
        return SplitSide {
            suppressed: true,
            reason: Some(suppression::SUPPRESSED_REASON),
            eligible: None,
            measured: None,
            unmeasured: None,
            positive: None,
            response_rate: None,
            positive_share: None,
        };
    }
    SplitSide {
        suppressed: false,
        reason: None,
        eligible: Some(eligible),
        measured: Some(measured),
        unmeasured: Some(eligible - measured),
        positive: Some(positive),
        response_rate: share(measured, eligible),
        positive_share: share(positive, measured),
    }
}

/// Compute a two-sided split summary with secondary suppression so neither
/// small side can be recovered from the other + the unsplit cohort.
#[must_use]
pub fn split_sides(
    first: &[RunChartInput],
    second: &[RunChartInput],
    threshold: f64,
    min_cell_count: usize,
) -> (SplitSide, SplitSide) {
    let (_, _, _, first_small) = tally_bucket(first, threshold, min_cell_count);
    let (_, _, _, second_small) = tally_bucket(second, threshold, min_cell_count);
    let suppress_both = (first_small && !second.is_empty()) || (second_small && !first.is_empty());
    (
        render_split_side(first, threshold, first_small || suppress_both),
        render_split_side(second, threshold, second_small || suppress_both),
    )
}

/// Compute the T-15d run chart by enrolment period with 3-sigma Shewhart
/// p-chart limits, small-period suppression, and attrition-bias flagging.
#[must_use]
pub fn run_chart(
    inputs: &[RunChartInput],
    threshold: f64,
    granularity: PeriodGranularity,
    min_cell_count: usize,
) -> RunChart {
    let mut grouped: BTreeMap<String, Vec<RunChartInput>> = BTreeMap::new();
    for &item in inputs {
        grouped
            .entry(granularity.bucket(item.enrolled_on))
            .or_default()
            .push(item);
    }

    let totals: Vec<PeriodTotals> = grouped
        .into_iter()
        .map(|(period, bucket)| {
            let (eligible, measured, positive, suppressed) =
                tally_bucket(&bucket, threshold, min_cell_count);
            PeriodTotals {
                period,
                eligible,
                measured,
                positive,
                suppressed,
            }
        })
        .collect();

    let (sum_pos, sum_meas): (usize, usize) = totals
        .iter()
        .filter(|t| !t.suppressed)
        .fold((0, 0), |(p, m), t| (p + t.positive, m + t.measured));
    let center_line = share(sum_pos, sum_meas);

    let mut prev: Option<(f64, f64)> = None;
    let periods = totals
        .into_iter()
        .map(|t| {
            if t.suppressed {
                return PeriodPoint {
                    period: t.period,
                    suppressed: true,
                    reason: Some(suppression::SUPPRESSED_REASON),
                    eligible: None,
                    measured: None,
                    unmeasured: None,
                    positive: None,
                    response_rate: None,
                    positive_share: None,
                    ucl: None,
                    lcl: None,
                    special_cause: None,
                    attrition_bias_flag: None,
                    attrition_note: None,
                };
            }
            let rr = share(t.measured, t.eligible);
            let pos = share(t.positive, t.measured);
            let (ucl, lcl, special_cause) = match (center_line, pos) {
                (Some(p_bar), Some(p)) if t.measured > 0 => {
                    let (ucl, lcl) = shewhart_limits(p_bar, t.measured);
                    (Some(ucl), Some(lcl), Some(p > ucl || p < lcl))
                }
                _ => (None, None, Some(false)),
            };
            let attrition_bias_flag = match (rr, pos) {
                (Some(curr_rr), Some(curr_pos)) => {
                    let flagged = prev.is_some_and(|(prev_rr, prev_pos)| {
                        curr_rr < prev_rr && curr_pos < prev_pos
                    });
                    prev = Some((curr_rr, curr_pos));
                    Some(flagged)
                }
                _ => Some(false),
            };
            let attrition_note = attrition_bias_flag
                .filter(|f| *f)
                .map(|_| ATTRITION_BIAS_NOTE);
            PeriodPoint {
                period: t.period,
                suppressed: false,
                reason: None,
                eligible: Some(t.eligible),
                measured: Some(t.measured),
                unmeasured: Some(t.eligible - t.measured),
                positive: Some(t.positive),
                response_rate: rr,
                positive_share: pos,
                ucl,
                lcl,
                special_cause,
                attrition_bias_flag,
                attrition_note,
            }
        })
        .collect();

    RunChart {
        design: RUN_CHART_DESIGN,
        granularity: granularity.as_str(),
        center_line,
        periods,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instruments;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, d).unwrap()
    }

    fn input(anchor: u32, screen: Option<(u32, f64)>) -> Input {
        Input {
            anchor: day(anchor),
            first_screen: screen.map(|(d, s)| (day(d), s)),
        }
    }

    #[test]
    fn an_unscreened_instance_is_in_the_denominator() {
        let phq9 = instruments::find("phq9").unwrap();
        let c = count(
            &[input(1, Some((3, 12.0))), input(1, None), input(1, None)],
            phq9,
            None,
        );
        assert_eq!((c.enrolled, c.screened, c.unscreened), (3, 1, 2));
        assert_eq!(share(c.screened, c.enrolled), Some(1.0 / 3.0));
    }

    #[test]
    fn positive_is_at_or_above_the_threshold_of_the_first_screen() {
        let phq9 = instruments::find("phq9").unwrap(); // threshold 10
        let c = count(
            &[
                input(1, Some((2, 10.0))),
                input(1, Some((2, 9.0))),
                input(1, Some((2, 20.0))),
            ],
            phq9,
            None,
        );
        assert_eq!((c.positive, c.negative), (Some(2), Some(1)));
    }

    #[test]
    fn an_instrument_without_a_threshold_has_no_positive_share() {
        let ies = instruments::find("ies_r").unwrap();
        let c = count(&[input(1, Some((2, 50.0)))], ies, None);
        assert_eq!((c.positive, c.negative), (None, None));
        assert_eq!(c.screened, 1);
    }

    #[test]
    fn a_late_first_screen_is_outside_the_window_and_counts_as_unscreened() {
        let phq9 = instruments::find("phq9").unwrap();
        let c = count(
            &[input(1, Some((4, 12.0))), input(1, Some((20, 12.0)))],
            phq9,
            Some(7),
        );
        assert_eq!((c.screened, c.unscreened), (1, 1));
        assert_eq!(c.days_to_first_screen, vec![3]);
    }

    #[test]
    fn a_score_dated_before_the_clock_is_day_zero() {
        let phq9 = instruments::find("phq9").unwrap();
        let c = count(&[input(10, Some((5, 3.0)))], phq9, None);
        assert_eq!(c.days_to_first_screen, vec![0]);
    }

    #[test]
    fn one_small_cell_withholds_everything() {
        let phq9 = instruments::find("phq9").unwrap();
        // 20 enrolled, 15 screened (3 positive: small), 5 unscreened.
        let mut inputs = Vec::new();
        for i in 0..15 {
            inputs.push(input(1, Some((2, if i < 3 { 15.0 } else { 2.0 }))));
        }
        for _ in 0..5 {
            inputs.push(input(1, None));
        }
        let c = count(&inputs, phq9, None);
        assert_eq!(c.positive, Some(3));
        assert!(
            withheld(&c, 10),
            "a small positive cell withholds reach too"
        );
        assert!(
            !withheld(&c, 3),
            "and nothing is withheld when none is small"
        );
    }

    #[test]
    fn an_empty_cohort_discloses_nothing_to_hide() {
        let phq9 = instruments::find("phq9").unwrap();
        let c = count(&[], phq9, None);
        assert!(!withheld(&c, 10));
        assert_eq!(share(0, 0), None);
    }

    fn rc(year: i32, month: u32, score: Option<f64>) -> RunChartInput {
        RunChartInput {
            enrolled_on: NaiveDate::from_ymd_opt(year, month, 10).unwrap(),
            score,
        }
    }

    #[test]
    fn run_chart_flags_falling_response_rate_with_falling_positive_share() {
        let mut inputs = Vec::new();
        // Month 1: 12 eligible, 12 measured (100% RR), 6 positive (50%).
        for i in 0..12 {
            inputs.push(rc(2026, 1, Some(if i < 6 { 12.0 } else { 2.0 })));
        }
        // Month 2: 20 eligible, 10 measured (50% RR), 5 positive / 10 (50% -> still same).
        // Make positive 3/10 (below min_cell if floor=5) -> use larger numbers:
        // Month 2: 40 eligible, 20 measured (50% RR), 6 positive (30%).
        for i in 0..40 {
            let score = (i < 20).then_some(if i < 6 { 12.0 } else { 2.0 });
            inputs.push(rc(2026, 2, score));
        }

        let chart = run_chart(&inputs, 10.0, PeriodGranularity::Month, 5);
        assert_eq!(chart.design, RUN_CHART_DESIGN);
        assert_eq!(chart.granularity, "month");
        assert_eq!(chart.periods.len(), 2);

        let p1 = &chart.periods[0];
        let p2 = &chart.periods[1];
        assert!(!p1.suppressed && !p2.suppressed);
        assert_eq!(p1.attrition_bias_flag, Some(false));
        assert_eq!(p1.attrition_note, None);
        assert_eq!(p2.eligible, Some(40));
        assert_eq!(p2.measured, Some(20));
        assert_eq!(p2.unmeasured, Some(20));
        assert_eq!(p2.positive, Some(6));
        assert_eq!(p2.attrition_bias_flag, Some(true));
        assert!(p2.attrition_note.is_some());
    }

    #[test]
    fn run_chart_suppresses_small_periods_without_leaking_into_center_line() {
        let mut inputs = Vec::new();
        // Period 1 (large): 20 eligible, 20 measured, 10 positive -> p = 0.50.
        for i in 0..20 {
            inputs.push(rc(2026, 1, Some(if i < 10 { 12.0 } else { 2.0 })));
        }
        // Period 2 (small): 3 eligible, 3 measured, 3 positive (would shift p_bar if leaked!).
        for _ in 0..3 {
            inputs.push(rc(2026, 2, Some(15.0)));
        }
        // Period 3 (quarter bucket check too): 20 eligible, 10 measured, 5 positive.
        for i in 0..20 {
            inputs.push(rc(
                2026,
                3,
                (i < 10).then_some(if i < 5 { 12.0 } else { 2.0 }),
            ));
        }
        let chart = run_chart(&inputs, 10.0, PeriodGranularity::Month, 5);
        // Only periods 1 and 3 are unsuppressed: (10 + 5) / (20 + 10) = 0.50 exactly.
        assert_eq!(chart.center_line, Some(0.5));
        assert!(!chart.periods[0].suppressed);
        assert!(chart.periods[1].suppressed);
        assert_eq!(chart.periods[1].eligible, None);
        assert!(!chart.periods[2].suppressed);
    }

    #[test]
    fn run_chart_computes_shewhart_p_chart_limits_and_always_sets_design_label() {
        let mut inputs = Vec::new();
        for i in 0..25 {
            inputs.push(rc(2026, 1, Some(if i < 5 { 12.0 } else { 2.0 })));
        }
        for i in 0..25 {
            inputs.push(rc(2026, 4, Some(if i < 20 { 12.0 } else { 2.0 })));
        }
        let chart = run_chart(&inputs, 10.0, PeriodGranularity::Quarter, 5);
        assert_eq!(chart.design, "uncontrolled_before_after");
        assert_eq!(chart.granularity, "quarter");
        assert_eq!(chart.periods[0].period, "2026-Q1");
        assert_eq!(chart.periods[1].period, "2026-Q2");
        assert_eq!(chart.center_line, Some(0.5));
        let p0 = &chart.periods[0];
        let ucl = p0.ucl.unwrap();
        let lcl = p0.lcl.unwrap();
        assert!((0.0..=1.0).contains(&lcl));
        assert!((0.0..=1.0).contains(&ucl));
        assert!(ucl > 0.5 && lcl < 0.5);
        // 5/25 = 0.20, 20/25 = 0.80 vs p_bar=0.50, 3*sqrt(0.25/25)=0.30 -> boundaries ~0.20..0.80.
        assert!(p0.special_cause.is_some());
    }

    #[test]
    fn split_sides_applies_secondary_suppression_and_never_imputes() {
        let first: Vec<RunChartInput> = (0..12)
            .map(|i| rc(2026, 1, Some(if i < 6 { 12.0 } else { 2.0 })))
            .collect();
        let second: Vec<RunChartInput> = (0..3).map(|_| rc(2026, 5, Some(12.0))).collect();
        let (a, b) = split_sides(&first, &second, 10.0, 5);
        assert!(
            a.suppressed,
            "large side suppressed via secondary suppression"
        );
        assert!(b.suppressed, "small side suppressed");
        assert_eq!(a.eligible, None);
        assert_eq!(b.eligible, None);

        let large_second: Vec<RunChartInput> = (0..12)
            .map(|i| rc(2026, 5, Some(if i < 6 { 12.0 } else { 2.0 })))
            .collect();
        let (ok_a, ok_b) = split_sides(&first, &large_second, 10.0, 5);
        assert!(!ok_a.suppressed && !ok_b.suppressed);
        assert_eq!(ok_a.measured, Some(12));
        assert_eq!(ok_b.measured, Some(12));
    }
}
