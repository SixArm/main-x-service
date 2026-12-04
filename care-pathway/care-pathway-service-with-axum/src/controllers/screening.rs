//! `GET /api/care-pathways/{pathway}/screening` — screening reach and
//! timing (spec §13 T-15c). See [`crate::screening`] for the counting and
//! the suppression rule; this module loads rows and renders.

use authentication_verifier::Action;
use axa::error::ErrorDetail;
use axa::extract::{Path, Query};
use axa::prelude::*;
use chrono::NaiveDate;
use uuid::Uuid;

use crate::auth::MaybeAuthUser;
use crate::controllers::access;
use crate::controllers::tba::{
    CohortQuery, analyze_cohort, build_attrition, load_cohort, load_features,
};
use crate::instruments::{self, Instrument};
use crate::models::care_pathways::Model as PathwayModel;
use crate::models::instance_measures;
use crate::screening;
use crate::split;
use crate::suppression;
use crate::tba;

/// Query parameters.
#[derive(Debug, serde::Deserialize)]
struct ScreeningQuery {
    /// The catalogued instrument to count screens on (required).
    instrument: Option<String>,
    /// Count only a first screen within this many days of the anchor.
    #[serde(default)]
    within_days: Option<i64>,
    /// `open` | `closed` | `all` (default), as for the cohort views.
    #[serde(default)]
    status: Option<String>,
}

fn refuse(reason: &str) -> Error {
    Error::CustomError(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        ErrorDetail::new("unprocessable_entity", reason),
    )
}

/// `GET /api/care-pathways/{pathway}/screening?instrument=&within_days=`.
#[debug_handler]
async fn screening_reach(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pathway): Path<String>,
    Query(query): Query<ScreeningQuery>,
) -> Result<Response> {
    let Some(instrument) = query.instrument.as_deref().and_then(instruments::find) else {
        return Err(refuse(
            "instrument is required and must be a catalogued instrument id",
        ));
    };
    if query.within_days.is_some_and(|d| d < 0) {
        return Err(refuse("within_days must not be negative"));
    }
    let template = PathwayModel::find_by_pid(&ctx.db, &pathway)
        .await
        .map_err(|_| Error::NotFound)?;
    // A masked caller may not see mental-health scores, and every
    // catalogued instrument is one: an aggregate must not reveal more than
    // the single read does.
    let granted = access::pathway_access(&ctx, &caller, Action::Read, template.pid).await?;
    if granted.masked {
        return Err(Error::NotFound);
    }

    let as_of_ms = chrono::Utc::now().timestamp_millis();
    let instances = load_cohort(&ctx, template.pid, query.status.as_deref()).await?;
    let pids: Vec<Uuid> = instances.iter().map(|i| i.pid).collect();
    let measures = if pids.is_empty() {
        Vec::new()
    } else {
        instance_measures::Model::for_instances(&ctx.db, &pids).await?
    };
    let inputs: Vec<screening::Input> = instances
        .iter()
        .map(|instance| {
            let first = measures
                .iter()
                .filter(|m| m.instance_pid == instance.pid)
                .filter(|m| m.instrument.as_deref() == Some(instrument.id))
                .filter_map(|m| m.value_numeric.map(|v| (m.recorded_on, v)))
                .min_by_key(|(on, _)| *on);
            screening::Input {
                anchor: instance
                    .clock_start_at
                    .map_or(instance.enrolled_on, |at| at.date_naive()),
                first_screen: first,
            }
        })
        .collect();

    let counts = screening::count(&inputs, instrument, query.within_days);
    let withheld = screening::withheld_for_deployment(&counts);

    let analyses = analyze_cohort(&ctx, &instances, as_of_ms).await?;
    let cohort_query = CohortQuery::with_status(query.status.clone());
    let attrition =
        build_attrition(&ctx, &template, &cohort_query, &analyses, withheld, None).await?;

    let body_instrument = serde_json::json!({
        "id": instrument.id, "name": instrument.name,
        "screen_at": instrument.screen_at,
    });
    let figures = if withheld {
        serde_json::json!({
            "withheld": true,
            "reason": suppression::SUPPRESSED_REASON,
            "note": "reach and positive share are withheld together when any \
                     cell, or the cohort, is small: a single withheld cell \
                     could otherwise be recovered by subtraction",
        })
    } else {
        let median = tba::percentile(&counts.days_to_first_screen, 0.50);
        let p90 = tba::percentile(&counts.days_to_first_screen, 0.90);
        serde_json::json!({
            "withheld": false,
            "denominator": { "enrolled": counts.enrolled },
            "reach": {
                "screened": counts.screened,
                "unscreened": counts.unscreened,
                "share": screening::share(counts.screened, counts.enrolled),
            },
            "time_to_first_screen_days": { "median": median, "p90": p90 },
            "positive": counts.positive.map(|positive| serde_json::json!({
                "of_screened": counts.screened,
                "count": positive,
                "share": screening::share(positive, counts.screened),
            })),
        })
    };
    format::json(serde_json::json!({
        "as_of": chrono::Utc::now(),
        "pathway": { "pid": template.pid, "name": template.name },
        "instrument": body_instrument,
        "anchor": "clock_start",
        "window_days": query.within_days,
        "status": query.status.as_deref().unwrap_or("all"),
        "figures": figures,
        "attrition": attrition,
        "note": "An instance with no screen is in the denominator. Counts the \
                 first screen on this instrument only, from the instance's \
                 clock start; a first screen after the window counts as \
                 unscreened. A positive screen is a prompt to assess, not a \
                 diagnosis, and a low positive share over a low reach is not \
                 a low rate: read the two together. Nothing here is per person.",
    }))
}

/// Query parameters for the T-15d run chart.
#[derive(Debug, serde::Deserialize)]
struct RunChartQuery {
    /// Catalogued instrument with a screening threshold (required).
    instrument: Option<String>,
    /// Optional follow-up measure name filter (case-insensitive).
    #[serde(default)]
    timepoint: Option<String>,
    /// `month` (default) | `quarter`.
    #[serde(default)]
    period: Option<String>,
    /// `open` | `closed` | `all` (default).
    #[serde(default)]
    status: Option<String>,
    /// Enrolment-date before/after cutoff (`YYYY-MM-DD`); mutually exclusive
    /// with `contains`/`excludes`.
    #[serde(default)]
    split_on: Option<NaiveDate>,
    /// T-14f cohort split inclusion predicates.
    #[serde(default)]
    contains: Option<String>,
    /// T-14f cohort split exclusion predicates.
    #[serde(default)]
    excludes: Option<String>,
}

fn pick_score(
    measures: &[instance_measures::Model],
    instance_pid: Uuid,
    instrument: &Instrument,
    timepoint: Option<&str>,
) -> Option<f64> {
    let matching = measures
        .iter()
        .filter(|m| m.instance_pid == instance_pid)
        .filter(|m| m.instrument.as_deref() == Some(instrument.id))
        .filter(|m| timepoint.is_none_or(|tp| m.name.eq_ignore_ascii_case(tp)))
        .filter_map(|m| m.value_numeric.map(|v| ((m.recorded_on, m.id), v)));
    matching.max_by_key(|(k, _)| *k).map(|(_, v)| v)
}

async fn resolve_run_chart_split(
    ctx: &AppContext,
    template: &PathwayModel,
    instances: &[crate::models::pathway_instances::Model],
    inputs: &[screening::RunChartInput],
    threshold: f64,
    query: &RunChartQuery,
) -> Result<Option<serde_json::Value>> {
    if query.split_on.is_some() && (query.contains.is_some() || query.excludes.is_some()) {
        return Err(refuse("split_on cannot be combined with contains/excludes"));
    }
    let min_cell = suppression::min_cell_count();
    if let Some(cutoff) = query.split_on {
        let rule = split::Rule {
            contains: vec![split::Predicate::EnrolledFrom(cutoff)],
            excludes: Vec::new(),
        };
        let features: Vec<split::Features> = instances
            .iter()
            .map(|i| split::Features::default().with_enrolled_on(i.enrolled_on))
            .collect();
        let (after_idx, before_idx) = split::partition(&rule, &features);
        let before: Vec<_> = before_idx.iter().map(|&i| inputs[i]).collect();
        let after: Vec<_> = after_idx.iter().map(|&i| inputs[i]).collect();
        let (before_side, after_side) =
            screening::split_sides(&before, &after, threshold, min_cell);
        return Ok(Some(serde_json::json!({
            "mode": "enrolled_on",
            "cutoff": cutoff,
            "before": before_side,
            "after": after_side,
        })));
    }
    let rule = split::Rule::parse(query.contains.as_deref(), query.excludes.as_deref())
        .map_err(|reason| refuse(&reason))?;
    if rule.is_identity() {
        return Ok(None);
    }
    let features = load_features(ctx, template, instances).await?;
    let (matched_idx, complement_idx) = split::partition(&rule, &features);
    let matched: Vec<_> = matched_idx.iter().map(|&i| inputs[i]).collect();
    let complement: Vec<_> = complement_idx.iter().map(|&i| inputs[i]).collect();
    let (matched_side, complement_side) =
        screening::split_sides(&matched, &complement, threshold, min_cell);
    Ok(Some(serde_json::json!({
        "mode": "rule",
        "contains": query.contains,
        "excludes": query.excludes,
        "matched": matched_side,
        "complement": complement_side,
    })))
}

/// `GET /api/care-pathways/{pathway}/screening/run-chart` (spec §13 T-15d).
#[debug_handler]
async fn screening_run_chart(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pathway): Path<String>,
    Query(query): Query<RunChartQuery>,
) -> Result<Response> {
    let Some(instrument) = query.instrument.as_deref().and_then(instruments::find) else {
        return Err(refuse(
            "instrument is required and must be a catalogued instrument id",
        ));
    };
    let Some(threshold) = instrument.screen_at else {
        return Err(refuse(
            "instrument has no endorsed screen_at threshold for run-chart charting",
        ));
    };
    let granularity = screening::PeriodGranularity::parse(query.period.as_deref())
        .map_err(|reason| refuse(&reason))?;

    let template = PathwayModel::find_by_pid(&ctx.db, &pathway)
        .await
        .map_err(|_| Error::NotFound)?;
    let granted = access::pathway_access(&ctx, &caller, Action::Read, template.pid).await?;
    if granted.masked {
        return Err(Error::NotFound);
    }

    let as_of_ms = chrono::Utc::now().timestamp_millis();
    let instances = load_cohort(&ctx, template.pid, query.status.as_deref()).await?;
    let pids: Vec<Uuid> = instances.iter().map(|i| i.pid).collect();
    let measures = if pids.is_empty() {
        Vec::new()
    } else {
        instance_measures::Model::for_instances(&ctx.db, &pids).await?
    };
    let timepoint = query
        .timepoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let inputs: Vec<screening::RunChartInput> = instances
        .iter()
        .map(|inst| screening::RunChartInput {
            enrolled_on: inst.enrolled_on,
            score: pick_score(&measures, inst.pid, instrument, timepoint),
        })
        .collect();

    let split =
        resolve_run_chart_split(&ctx, &template, &instances, &inputs, threshold, &query).await?;
    let chart = screening::run_chart(
        &inputs,
        threshold,
        granularity,
        suppression::min_cell_count(),
    );
    let suppressed_any = chart.periods.iter().any(|p| p.suppressed);
    let analyses = analyze_cohort(&ctx, &instances, as_of_ms).await?;
    let cohort_query = CohortQuery::with_status(query.status.clone());
    let attrition = build_attrition(
        &ctx,
        &template,
        &cohort_query,
        &analyses,
        suppressed_any,
        None,
    )
    .await?;

    format::json(serde_json::json!({
        "as_of": chrono::Utc::now(),
        "design": screening::RUN_CHART_DESIGN,
        "pathway": { "pid": template.pid, "name": template.name },
        "instrument": {
            "id": instrument.id,
            "name": instrument.name,
            "screen_at": threshold,
        },
        "timepoint": timepoint,
        "status": query.status.as_deref().unwrap_or("all"),
        "run_chart": chart,
        "split": split,
        "attrition": attrition,
        "note": "Uncontrolled before/after run chart with 3-sigma Shewhart p-chart limits. \
                 Missing follow-up measures are reported, never imputed, and no reduction or \
                 causal attribution is computed.",
    }))
}

/// Pathway-scoped routes (prefix `/api/care-pathways`), added before the
/// registry's `/{pid}` capture.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/care-pathways")
        .add("/{pathway}/screening", get(screening_reach))
        .add("/{pathway}/screening/run-chart", get(screening_run_chart))
}
