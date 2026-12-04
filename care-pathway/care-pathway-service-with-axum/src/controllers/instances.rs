//! Care-pathway **instance layer** — a patient enrolled on a pathway
//! template, with a status/urgency lifecycle, a step-completion log, a
//! care-team roster, recorded events, and a scheduled next review.
//! Operational state that references a `person:` URN and the template
//! pid; it is **not** part of the matcher payload (the registry owns
//! pathway identities). The derived views (caseload, overdue reviews,
//! chronic cohorts, care-team load) live at the end.

use axa::error::ErrorDetail;
use axa::extract::{Json, Path, Query};
use axa::prelude::*;
use uuid::Uuid;

use authentication_verifier::Action;

use crate::auth::MaybeAuthUser;
use crate::controllers::access;
use crate::instances as rules;
use crate::instruments;
use crate::models::audit_logs::Model as Audit;
use crate::models::care_pathways::Model as PathwayModel;
use crate::models::instance_measures::NewMeasure;
use crate::models::pathway_instances::NewInstance;
use crate::models::{
    instance_events, instance_measures, instance_segments, instance_steps, instance_team,
    pathway_instances,
};

/// `422` with a reason.
fn refuse(reason: &str) -> Error {
    Error::CustomError(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        ErrorDetail::new("unprocessable_entity", reason),
    )
}

/// Epoch milliseconds of a stored timestamp (spec T-14j; the same
/// small local helper `controllers::exports`/`controllers::tba` each
/// keep their own copy of rather than sharing one across modules).
fn ms(at: chrono::DateTime<chrono::FixedOffset>) -> i64 {
    at.timestamp_millis()
}

/// A date at midnight UTC, in epoch milliseconds.
fn date_ms(date: chrono::NaiveDate) -> i64 {
    date.and_hms_opt(0, 0, 0)
        .map_or(0, |dt| dt.and_utc().timestamp_millis())
}

/// Parse a pid or 404.
fn pid(raw: &str) -> Result<Uuid> {
    Uuid::parse_str(raw).map_err(|_| Error::NotFound)
}

/// Validate a `person:<uuid>` subject URN.
fn valid_subject(value: &str) -> bool {
    value
        .split_once(':')
        .is_some_and(|(scheme, id)| scheme == "person" && Uuid::parse_str(id).is_ok())
}

/// Validate a `worker:`/`person:`/`organization:` team-member URN.
fn valid_member(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, id)| {
        matches!(scheme, "worker" | "person" | "organization") && Uuid::parse_str(id).is_ok()
    })
}

/// Find one live instance, or 404.
async fn find_instance(ctx: &AppContext, raw: &str) -> Result<pathway_instances::Model> {
    pathway_instances::Model::find_live(&ctx.db, pid(raw)?)
        .await?
        .ok_or(Error::NotFound)
}

/// Find one live instance and take the record-level decision on it
/// (spec T-15h). A caller under a `mask` obligation may read but not
/// write: the write responses carry `subject_ref`, so fail closed.
async fn authorized_instance(
    ctx: &AppContext,
    caller: &MaybeAuthUser,
    action: Action,
    raw: &str,
) -> Result<(pathway_instances::Model, access::Access)> {
    let instance = find_instance(ctx, raw).await?;
    let granted = access::instance_access(ctx, caller, action, &instance).await?;
    if granted.masked && action != Action::Read {
        return Err(Error::NotFound);
    }
    Ok((instance, granted))
}

/// An instance as JSON, with `subject_ref` withheld under a `mask`
/// obligation.
fn mask_instance(instance: &pathway_instances::Model, access: access::Access) -> serde_json::Value {
    let mut value = serde_json::to_value(instance).unwrap_or_default();
    if access.masked
        && let Some(object) = value.as_object_mut()
    {
        object.insert("subject_ref".to_string(), serde_json::Value::Null);
    }
    value
}

/// `POST /api/care-pathways/{pathway}/instances` body.
#[derive(Debug, serde::Deserialize)]
struct EnrollPayload {
    subject_ref: String,
    #[serde(default)]
    urgency: Option<String>,
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    enrolled_on: Option<chrono::NaiveDate>,
    #[serde(default)]
    next_review_on: Option<chrono::NaiveDate>,
    /// Optional initial steps (ordered).
    #[serde(default)]
    steps: Vec<String>,
}

/// `POST /api/care-pathways/{pathway}/instances` — enrol a subject on a
/// pathway template. Copies the declared steps into the instance's
/// checklist.
#[debug_handler]
async fn enroll(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pathway): Path<String>,
    Json(payload): Json<EnrollPayload>,
) -> Result<Response> {
    if !valid_subject(&payload.subject_ref) {
        return Err(refuse("subject_ref must be a person:<uuid> URN"));
    }
    let urgency = payload
        .urgency
        .clone()
        .unwrap_or_else(|| "routine".to_string());
    if !rules::URGENCY_LEVELS.contains(&urgency.as_str()) {
        return Err(refuse(&format!(
            "urgency must be one of {:?}",
            rules::URGENCY_LEVELS
        )));
    }
    if let Some(ref tier) = payload.tier
        && !rules::CARE_TIERS.contains(&tier.as_str())
    {
        return Err(refuse(&format!(
            "tier must be one of {:?}",
            rules::CARE_TIERS
        )));
    }
    // The template must exist (registry ownership; 404 otherwise).
    let template = PathwayModel::find_by_pid(&ctx.db, &pathway)
        .await
        .map_err(|_| Error::NotFound)?;
    if access::pathway_access(&ctx, &caller, Action::Write, template.pid)
        .await?
        .masked
    {
        return Err(Error::NotFound);
    }
    let enrolled_on = payload
        .enrolled_on
        .unwrap_or_else(|| chrono::Utc::now().date_naive());
    let clock_start_at = payload
        .enrolled_on
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or_else(
            || chrono::Utc::now().into(),
            |dt| chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(dt, chrono::Utc).into(),
        );
    let mut txn = ctx.db.begin().await?;
    let instance = pathway_instances::Model::insert(
        &mut *txn,
        &NewInstance {
            pathway_pid: template.pid,
            subject_ref: &payload.subject_ref,
            status: "active",
            urgency: &urgency,
            tier: payload.tier.as_deref(),
            enrolled_on,
            next_review_on: payload.next_review_on,
            closed_on: None,
            closure_reason: None,
            outcome: None,
            // The time-based-analysis clock starts at enrolment, at real
            // resolution rather than the day resolution `enrolled_on`
            // carries — see `spec/time-based-analysis.md` §5.2.
            clock_start_at: Some(clock_start_at),
            clock_stop_at: None,
        },
    )
    .await?;
    for (index, label) in payload.steps.iter().enumerate() {
        if label.trim().is_empty() {
            continue;
        }
        instance_steps::Model::insert(
            &mut *txn,
            instance.pid,
            label,
            false,
            None,
            i32::try_from(index).unwrap_or(i32::MAX),
        )
        .await?;
    }
    Audit::record(
        &mut *txn,
        instance.pid,
        "instance_enrolled",
        caller.actor(),
        Some(serde_json::json!({
            "pathway_pid": template.pid,
            "urgency": urgency,
            "tier": payload.tier,
        })),
    )
    .await?;
    txn.commit().await?;
    format::json(instance)
}

/// `GET /api/care-pathways/{pathway}/instances` — the template's live
/// instances (newest first).
#[debug_handler]
async fn list_for_pathway(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pathway): Path<String>,
) -> Result<Response> {
    let template = PathwayModel::find_by_pid(&ctx.db, &pathway)
        .await
        .map_err(|_| Error::NotFound)?;
    let granted = access::pathway_access(&ctx, &caller, Action::Read, template.pid).await?;
    let rows = pathway_instances::Model::for_pathway_newest_first(&ctx.db, template.pid).await?;
    format::json(
        rows.iter()
            .map(|r| mask_instance(r, granted))
            .collect::<Vec<_>>(),
    )
}

/// `GET /api/instances/{pid}` — one instance with its steps, care team,
/// and event log.
#[debug_handler]
async fn get_instance(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
) -> Result<Response> {
    let (instance, access) = authorized_instance(&ctx, &caller, Action::Read, &raw).await?;
    let mut steps = instance_steps::Model::for_instance(&ctx.db, instance.pid).await?;
    steps.sort_by_key(|s| s.position);
    let team = instance_team::Model::for_instance(&ctx.db, instance.pid).await?;
    let events = instance_events::Model::for_instance_newest_first(&ctx.db, instance.pid).await?;
    let measures =
        instance_measures::Model::for_instance_newest_first(&ctx.db, instance.pid).await?;
    let measures: Vec<MeasureView<'_>> = measures
        .iter()
        .filter(|m| !(access.masked && access::withheld_when_masked(m)))
        .map(MeasureView::of)
        .collect();
    format::json(serde_json::json!({
        "instance": mask_instance(&instance, access), "steps": steps, "team": team,
        "events": events, "measures": measures,
        "masked": access.masked,
    }))
}

/// `POST /api/instances/{pid}/status` body.
#[derive(Debug, serde::Deserialize)]
struct StatusPayload {
    to: String,
    #[serde(default)]
    reason: Option<String>,
    /// Recorded outcome (declared at close; validated against
    /// [`rules::OUTCOMES`]).
    #[serde(default)]
    outcome: Option<String>,
}

/// `POST /api/instances/{pid}/status` — the enrolment lifecycle move
/// (pure machine); closing stamps `closed_on` + `closure_reason`.
#[debug_handler]
async fn set_status(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
    Json(payload): Json<StatusPayload>,
) -> Result<Response> {
    if let Some(outcome) = payload.outcome.as_deref()
        && !rules::OUTCOMES.contains(&outcome)
    {
        return Err(refuse(&format!(
            "outcome must be one of {:?}",
            rules::OUTCOMES
        )));
    }
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    rules::instance_transition(&instance.status, &payload.to).map_err(|r| refuse(&r))?;
    if payload.outcome.is_some() && !rules::is_terminal(&payload.to) {
        return Err(refuse(
            "an outcome is only recorded when closing the instance",
        ));
    }
    let from = instance.status.clone();
    let instance_pid = instance.pid;
    let today = chrono::Utc::now().date_naive();
    let updated = if rules::is_terminal(&payload.to) {
        // Closing the instance stops its time-based-analysis clock. The
        // clock stops on a recorded lifecycle transition with its own
        // audit row, never on a metric-only milestone — see
        // `spec/time-based-analysis.md` §12.3.
        instance
            .close(
                &ctx.db,
                &payload.to,
                today,
                chrono::Utc::now().into(),
                payload.reason.as_deref(),
                payload.outcome.as_deref(),
            )
            .await?
    } else {
        instance.set_status(&ctx.db, &payload.to).await?
    };
    Audit::record(
        &ctx.db,
        instance_pid,
        "instance_status_changed",
        caller.actor(),
        Some(serde_json::json!({ "from": from, "to": payload.to })),
    )
    .await?;
    format::json(updated)
}

/// `POST /api/instances/{pid}/review` body.
#[derive(Debug, serde::Deserialize)]
struct ReviewPayload {
    #[serde(default)]
    note: Option<String>,
    /// The next review date to schedule (chronic cadence).
    next_review_on: chrono::NaiveDate,
}

/// `POST /api/instances/{pid}/review` — record a review event and
/// reschedule the next review (the chronic-management cadence).
#[debug_handler]
async fn record_review(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
    Json(payload): Json<ReviewPayload>,
) -> Result<Response> {
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    if rules::is_terminal(&instance.status) {
        return Err(refuse("a closed instance is not reviewed"));
    }
    let instance_pid = instance.pid;
    let updated = instance
        .set_next_review(&ctx.db, payload.next_review_on)
        .await?;
    instance_events::Model::insert(
        &ctx.db,
        instance_pid,
        "review",
        chrono::Utc::now().into(),
        payload.note.as_deref(),
        caller.actor(),
    )
    .await?;
    Audit::record(
        &ctx.db,
        instance_pid,
        "instance_reviewed",
        caller.actor(),
        None,
    )
    .await?;
    format::json(updated)
}

/// `POST /api/instances/{pid}/urgency` body.
#[derive(Debug, serde::Deserialize)]
struct UrgencyPayload {
    to: String,
    #[serde(default)]
    note: Option<String>,
}

/// `POST /api/instances/{pid}/urgency` — change urgency; records an
/// `escalation` / `de_escalation` event by direction.
#[debug_handler]
async fn set_urgency(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
    Json(payload): Json<UrgencyPayload>,
) -> Result<Response> {
    if !rules::URGENCY_LEVELS.contains(&payload.to.as_str()) {
        return Err(refuse(&format!(
            "urgency must be one of {:?}",
            rules::URGENCY_LEVELS
        )));
    }
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    let from_rank = rules::URGENCY_LEVELS
        .iter()
        .position(|u| *u == instance.urgency);
    let to_rank = rules::URGENCY_LEVELS.iter().position(|u| *u == payload.to);
    let kind = match (from_rank, to_rank) {
        (Some(f), Some(t)) if t > f => "escalation",
        (Some(f), Some(t)) if t < f => "de_escalation",
        _ => "note",
    };
    let from = instance.urgency.clone();
    let instance_pid = instance.pid;
    let updated = instance.set_urgency(&ctx.db, &payload.to).await?;
    instance_events::Model::insert(
        &ctx.db,
        instance_pid,
        kind,
        chrono::Utc::now().into(),
        payload.note.as_deref(),
        caller.actor(),
    )
    .await?;
    Audit::record(
        &ctx.db,
        instance_pid,
        "instance_urgency_changed",
        caller.actor(),
        Some(serde_json::json!({ "from": from, "to": payload.to })),
    )
    .await?;
    format::json(updated)
}

/// `POST /api/instances/{pid}/tier` body (spec T-15e).
#[derive(Debug, serde::Deserialize)]
struct TierPayload {
    to: String,
    #[serde(default)]
    note: Option<String>,
}

/// `POST /api/instances/{pid}/tier` — step care up or down
/// (`universal`, `targeted`, `specialist`); records a
/// `tier_stepped_up` / `tier_stepped_down` event reaching `event_log`.
#[debug_handler]
async fn set_tier(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
    Json(payload): Json<TierPayload>,
) -> Result<Response> {
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    let kind = rules::tier_transition(&instance.status, instance.tier.as_deref(), &payload.to)
        .map_err(|e| refuse(&e))?;
    let from = instance.tier.clone();
    let instance_pid = instance.pid;
    let updated = instance.set_tier(&ctx.db, &payload.to).await?;
    instance_events::Model::insert(
        &ctx.db,
        instance_pid,
        kind,
        chrono::Utc::now().into(),
        payload.note.as_deref(),
        caller.actor(),
    )
    .await?;
    Audit::record(
        &ctx.db,
        instance_pid,
        "instance_tier_changed",
        caller.actor(),
        Some(serde_json::json!({
            "from": from,
            "to": payload.to,
            "event_kind": kind,
        })),
    )
    .await?;
    format::json(updated)
}

/// `POST /api/instances/{pid}/steps/{step}/complete` — mark a step
/// done (stamps `done_on`; idempotent).
#[debug_handler]
async fn complete_step(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path((raw, step_raw)): Path<(String, String)>,
) -> Result<Response> {
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    let step = instance_steps::Model::find_by_pid(&ctx.db, pid(&step_raw)?)
        .await?
        .filter(|s| s.instance_pid == instance.pid)
        .ok_or(Error::NotFound)?;
    if step.done {
        return format::json(step);
    }
    let step_pid = step.pid;
    let updated = step
        .complete(&ctx.db, chrono::Utc::now().date_naive())
        .await?;
    Audit::record(
        &ctx.db,
        step_pid,
        "instance_step_completed",
        caller.actor(),
        None,
    )
    .await?;
    format::json(updated)
}

/// `POST /api/instances/{pid}/team` body.
#[derive(Debug, serde::Deserialize)]
struct TeamPayload {
    member_ref: String,
    role: String,
}

/// `POST /api/instances/{pid}/team` — add a care-team member
/// (`422` if the (member, role) pair is already on the team).
#[debug_handler]
async fn add_team_member(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
    Json(payload): Json<TeamPayload>,
) -> Result<Response> {
    if !valid_member(&payload.member_ref) {
        return Err(refuse(
            "member_ref must be a worker:/person:/organization: URN",
        ));
    }
    if !rules::TEAM_ROLES.contains(&payload.role.as_str()) {
        return Err(refuse(&format!(
            "role must be one of {:?}",
            rules::TEAM_ROLES
        )));
    }
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    let existing =
        instance_team::Model::find(&ctx.db, instance.pid, &payload.member_ref, &payload.role)
            .await?;
    if existing.is_some() {
        return Err(refuse(
            "that member already holds that role on this instance",
        ));
    }
    let row =
        instance_team::Model::insert(&ctx.db, instance.pid, &payload.member_ref, &payload.role)
            .await?;
    Audit::record(
        &ctx.db,
        instance.pid,
        "instance_team_added",
        caller.actor(),
        Some(serde_json::json!({ "member_ref": payload.member_ref, "role": payload.role })),
    )
    .await?;
    format::json(row)
}

/// `POST /api/instances/{pid}/events` body.
#[derive(Debug, serde::Deserialize)]
struct EventPayload {
    kind: String,
    #[serde(default)]
    note: Option<String>,
}

/// `POST /api/instances/{pid}/events` — record a free event (note /
/// referral / …). Reviews and escalations have their own endpoints.
#[debug_handler]
async fn add_event(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
    Json(payload): Json<EventPayload>,
) -> Result<Response> {
    if !rules::EVENT_KINDS.contains(&payload.kind.as_str()) {
        return Err(refuse(&format!(
            "kind must be one of {:?}",
            rules::EVENT_KINDS
        )));
    }
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    let row = instance_events::Model::insert(
        &ctx.db,
        instance.pid,
        &payload.kind,
        chrono::Utc::now().into(),
        payload.note.as_deref(),
        caller.actor(),
    )
    .await?;
    format::json(row)
}

// ─── Derived views ──────────────────────────────────────────────────────────

/// The open instances the caller may read, each with its access: those
/// on a pathway the record-level policy denies are left out, so an
/// aggregate never reveals more than the single read (spec T-15h).
async fn visible_open(
    ctx: &AppContext,
    caller: &MaybeAuthUser,
) -> Result<Vec<(pathway_instances::Model, access::Access)>> {
    let mut visibility = access::Visibility::new(ctx, caller);
    let mut out = Vec::new();
    for instance in pathway_instances::Model::open(&ctx.db).await? {
        if let Some(granted) = visibility.read(instance.pathway_pid).await? {
            out.push((instance, granted));
        }
    }
    Ok(out)
}

/// `GET /api/instances/caseload` — active instances by care setting and
/// urgency (setting comes from each instance's pathway template), plus
/// the emergency/urgent count.
#[debug_handler]
async fn caseload(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let instances: Vec<pathway_instances::Model> = visible_open(&ctx, &caller)
        .await?
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    let templates = PathwayModel::list(&ctx.db, 1000).await?;
    let mut setting_of: std::collections::BTreeMap<Uuid, String> =
        std::collections::BTreeMap::new();
    for template in &templates {
        let setting = template
            .to_pathway()
            .ok()
            .and_then(|p| p.care_setting.map(|s| format!("{s:?}")))
            .unwrap_or_else(|| "unspecified".to_string());
        setting_of.insert(template.pid, setting);
    }
    let mut by_setting: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut by_urgency: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut by_tier: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for instance in &instances {
        let setting = setting_of
            .get(&instance.pathway_pid)
            .cloned()
            .unwrap_or_else(|| "unspecified".to_string());
        *by_setting.entry(setting).or_default() += 1;
        *by_urgency.entry(instance.urgency.clone()).or_default() += 1;
        *by_tier
            .entry(
                instance
                    .tier
                    .clone()
                    .unwrap_or_else(|| "unassigned".to_string()),
            )
            .or_default() += 1;
    }
    let urgent = instances
        .iter()
        .filter(|i| matches!(i.urgency.as_str(), "urgent" | "emergency"))
        .count();
    format::json(serde_json::json!({
        "as_of": chrono::Utc::now(),
        "note": "open instances (active + on_hold); setting from each instance's pathway template",
        "open": instances.len(),
        "by_setting": by_setting,
        "by_urgency": by_urgency,
        "by_tier": by_tier,
        "urgent_or_emergency": urgent,
    }))
}

/// `GET /api/instances/overdue-reviews` — open instances whose
/// `next_review_on` has passed (or is unset), most overdue first — the
/// chronic-management review register.
#[debug_handler]
async fn overdue_reviews(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let today = chrono::Utc::now().date_naive();
    let instances = visible_open(&ctx, &caller).await?;
    let mut rows: Vec<(i64, serde_json::Value)> = instances
        .iter()
        .filter_map(|(instance, granted)| {
            let overdue_days = instance
                .next_review_on
                .map_or(i64::MAX, |due| (today - due).num_days());
            (overdue_days > 0).then(|| {
                (
                    overdue_days,
                    serde_json::json!({
                        "pid": instance.pid,
                        "subject_ref": (!granted.masked).then_some(&instance.subject_ref),
                        "urgency": instance.urgency,
                        "next_review_on": instance.next_review_on,
                        "overdue_days": if overdue_days == i64::MAX {
                            serde_json::Value::Null
                        } else {
                            serde_json::json!(overdue_days)
                        },
                        "unscheduled": instance.next_review_on.is_none(),
                    }),
                )
            })
        })
        .collect();
    rows.sort_by_key(|(days, _)| std::cmp::Reverse(*days));
    format::json(serde_json::json!({
        "as_of": today,
        "note": "open instances past next_review_on (or with none scheduled); \
                 unscheduled sort first",
        "overdue": rows.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
    }))
}

/// `?idle_days=` (spec T-14j). Zero, negative, or unparseable falls
/// back to the default: "a tuning knob never errors", since an
/// idle-day threshold is a lens setting, not a business promise like
/// `target_days` on the standards endpoint. (Pagination's `?limit=` no
/// longer works this way: a bad page size is a `422`.)
#[derive(Debug, Default, serde::Deserialize)]
struct StalledQuery {
    #[serde(default)]
    idle_days: Option<i64>,
}

const DEFAULT_IDLE_DAYS: i64 = 60;

/// One instance's running latest-per-source accumulator, folded into a
/// [`rules::LastActivity`] once every source has been scanned.
#[derive(Debug, Default, Clone, Copy)]
struct LatestBySource {
    segment_start: Option<i64>,
    segment_end: Option<i64>,
    step_done: Option<i64>,
    event: Option<i64>,
}

/// Bulk-load every candidate instance's latest segment start/end, step
/// completion, and event occurrence, in three bounded queries (no
/// N+1), grouped by instance pid — the same shape every other cohort
/// loader in this crate uses.
async fn load_last_activity_inputs(
    ctx: &AppContext,
    pids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, rules::LastActivity>> {
    let mut latest: std::collections::HashMap<Uuid, LatestBySource> =
        std::collections::HashMap::new();
    if pids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let segment_rows = instance_segments::Model::for_instances(&ctx.db, pids).await?;
    for row in &segment_rows {
        let entry = latest.entry(row.instance_pid).or_default();
        entry.segment_start = Some(
            entry
                .segment_start
                .unwrap_or(i64::MIN)
                .max(ms(row.started_at)),
        );
        if let Some(ended_at) = row.ended_at {
            entry.segment_end = Some(entry.segment_end.unwrap_or(i64::MIN).max(ms(ended_at)));
        }
    }

    let step_rows = instance_steps::Model::for_instances(&ctx.db, pids).await?;
    for row in &step_rows {
        if let Some(done_on) = row.done_on {
            let entry = latest.entry(row.instance_pid).or_default();
            entry.step_done = Some(entry.step_done.unwrap_or(i64::MIN).max(date_ms(done_on)));
        }
    }

    let event_rows = instance_events::Model::for_instances(&ctx.db, pids).await?;
    for row in &event_rows {
        let entry = latest.entry(row.instance_pid).or_default();
        entry.event = Some(entry.event.unwrap_or(i64::MIN).max(ms(row.occurred_at)));
    }

    Ok(latest
        .into_iter()
        .map(|(pid, by_source)| {
            (
                pid,
                rules::last_activity(
                    0,
                    by_source.segment_start,
                    by_source.segment_end,
                    by_source.step_done,
                    by_source.event,
                ),
            )
        })
        .collect())
}

/// `GET /api/instances/stalled?idle_days=N` (spec T-14j, default 60,
/// echoed) — open instances whose last recorded activity is older than
/// `idle_days`, sorted most-idle first, each row naming its
/// last-activity source. Complements `overdue-reviews` (a due date)
/// with an observed-silence test; the timeout is retroactive
/// (idle-since is the last activity time itself, per
/// [`rules::is_stalled`]'s own doc). Never grouped by actor.
#[debug_handler]
async fn stalled(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Query(query): Query<StalledQuery>,
) -> Result<Response> {
    let idle_days = query
        .idle_days
        .filter(|&d| d > 0)
        .unwrap_or(DEFAULT_IDLE_DAYS);
    let as_of = chrono::Utc::now();
    let as_of_ms = as_of.timestamp_millis();

    let instances = visible_open(&ctx, &caller).await?;
    let pids: Vec<Uuid> = instances.iter().map(|(i, _)| i.pid).collect();
    let by_pid = load_last_activity_inputs(&ctx, &pids).await?;

    let mut rows: Vec<(i64, serde_json::Value)> = instances
        .iter()
        .filter_map(|(instance, granted)| {
            let activity = by_pid.get(&instance.pid).copied().unwrap_or_else(|| {
                rules::last_activity(date_ms(instance.enrolled_on), None, None, None, None)
            });
            let idle_ms = as_of_ms.saturating_sub(activity.at_ms);
            rules::is_stalled(activity.at_ms, as_of_ms, idle_days).then(|| {
                (
                    idle_ms,
                    serde_json::json!({
                        "pid": instance.pid,
                        "subject_ref": (!granted.masked).then_some(&instance.subject_ref),
                        "urgency": instance.urgency,
                        "last_activity_at_ms": activity.at_ms,
                        "last_activity_source": activity.source,
                        "idle_days": idle_ms / 86_400_000,
                    }),
                )
            })
        })
        .collect();
    rows.sort_by_key(|(idle_ms, _)| std::cmp::Reverse(*idle_ms));

    format::json(serde_json::json!({
        "as_of": as_of,
        "idle_days": idle_days,
        "note": "open instances (active + on_hold) whose last recorded activity \
                 -- latest of segment start/end, step done_on, or event \
                 occurred_at (a recorded review is an event too) -- is strictly \
                 older than idle_days; idle-since is the activity time itself, \
                 never when the silence was noticed. Never grouped by actor.",
        "stalled": rows.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
    }))
}

/// `GET /api/care-pathways/{pathway}/cohort` — the chronic cohort on
/// one pathway: instance counts by status + urgency, and step
/// completion across the active cohort.
#[debug_handler]
async fn cohort(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pathway): Path<String>,
) -> Result<Response> {
    let template = PathwayModel::find_by_pid(&ctx.db, &pathway)
        .await
        .map_err(|_| Error::NotFound)?;
    access::pathway_access(&ctx, &caller, Action::Read, template.pid).await?;
    let instances = pathway_instances::Model::cohort(&ctx.db, template.pid, None, None).await?;
    let mut by_status: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut by_urgency: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut by_tier: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for instance in &instances {
        *by_status.entry(instance.status.clone()).or_default() += 1;
        *by_urgency.entry(instance.urgency.clone()).or_default() += 1;
        *by_tier
            .entry(
                instance
                    .tier
                    .clone()
                    .unwrap_or_else(|| "unassigned".to_string()),
            )
            .or_default() += 1;
    }
    let instance_pids: Vec<Uuid> = instances.iter().map(|i| i.pid).collect();
    let (mut steps_done, mut steps_total) = (0usize, 0usize);
    if !instance_pids.is_empty() {
        let steps = instance_steps::Model::for_instances(&ctx.db, &instance_pids).await?;
        steps_total = steps.len();
        steps_done = steps.iter().filter(|s| s.done).count();
    }
    format::json(serde_json::json!({
        "as_of": chrono::Utc::now(),
        "pathway": { "pid": template.pid, "name": template.name },
        "instances": instances.len(),
        "by_status": by_status,
        "by_urgency": by_urgency,
        "by_tier": by_tier,
        "step_completion": { "done": steps_done, "total": steps_total },
    }))
}

/// `GET /api/instances/care-team-load` — active-instance count per care
/// team member (with their roles), the per-provider caseload lens.
#[debug_handler]
async fn care_team_load(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let open: std::collections::HashSet<Uuid> = visible_open(&ctx, &caller)
        .await?
        .into_iter()
        .map(|(i, _)| i.pid)
        .collect();
    let team = instance_team::Model::all(&ctx.db).await?;
    // member → (open instance set, roles)
    let mut per_member: std::collections::BTreeMap<
        String,
        (
            std::collections::HashSet<Uuid>,
            std::collections::BTreeSet<String>,
        ),
    > = std::collections::BTreeMap::new();
    for row in &team {
        if !open.contains(&row.instance_pid) {
            continue;
        }
        let entry = per_member.entry(row.member_ref.clone()).or_default();
        entry.0.insert(row.instance_pid);
        entry.1.insert(row.role.clone());
    }
    let mut members: Vec<serde_json::Value> = per_member
        .iter()
        .map(|(member, (instances, roles))| {
            serde_json::json!({
                "member_ref": member,
                "open_instances": instances.len(),
                "roles": roles,
            })
        })
        .collect();
    members.sort_by_key(|m| std::cmp::Reverse(m["open_instances"].as_u64().unwrap_or(0)));
    format::json(serde_json::json!({
        "as_of": chrono::Utc::now(),
        "note": "open-instance load per care-team member (active + on_hold)",
        "members": members,
    }))
}

/// `POST /api/instances/{pid}/measures` body.
#[derive(Debug, serde::Deserialize)]
struct MeasurePayload {
    /// Required unless `instrument` is given, which supplies a default.
    #[serde(default)]
    name: String,
    #[serde(default)]
    value_numeric: Option<f64>,
    #[serde(default)]
    value_text: Option<String>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    recorded_on: Option<chrono::NaiveDate>,
    /// A catalogued instrument ([`instruments`]). When set, the measure
    /// is that instrument's total score: `value_numeric` is required and
    /// range-checked, and `name` defaults to the instrument's name.
    #[serde(default)]
    instrument: Option<String>,
}

/// A recorded measure plus what is derived from it on read. The derived
/// `screen_positive` is never stored, so a corrected score corrects it.
#[derive(Debug, serde::Serialize)]
struct MeasureView<'a> {
    #[serde(flatten)]
    measure: &'a instance_measures::Model,
    /// A positive screen on the named instrument's threshold. `null` when
    /// no instrument, no threshold, or no score exists to derive from.
    screen_positive: Option<bool>,
}

impl<'a> MeasureView<'a> {
    fn of(measure: &'a instance_measures::Model) -> Self {
        Self {
            screen_positive: instruments::screen_positive(
                measure.instrument.as_deref(),
                measure.value_numeric,
            ),
            measure,
        }
    }
}

/// `POST /api/instances/{pid}/measures` — record a clinical / PROM
/// measure (a numeric or text value; at least one required). A measure
/// naming a catalogued `instrument` must be an in-range numeric score.
#[debug_handler]
async fn record_measure(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(raw): Path<String>,
    Json(payload): Json<MeasurePayload>,
) -> Result<Response> {
    let instrument = match payload.instrument.as_deref() {
        Some(id) => {
            Some(instruments::check_score(id, payload.value_numeric).map_err(|e| refuse(&e))?)
        }
        None => None,
    };
    let name = match (payload.name.trim(), instrument) {
        ("", Some(i)) => i.name,
        ("", None) => return Err(refuse("name is required")),
        (given, _) => given,
    };
    if payload.value_numeric.is_none() && payload.value_text.as_deref().is_none_or(str::is_empty) {
        return Err(refuse("a value_numeric or value_text is required"));
    }
    let instance = authorized_instance(&ctx, &caller, Action::Write, &raw)
        .await?
        .0;
    let row = instance_measures::Model::insert(
        &ctx.db,
        &NewMeasure {
            instance_pid: instance.pid,
            name,
            value_numeric: payload.value_numeric,
            value_text: payload.value_text.as_deref(),
            unit: payload.unit.as_deref(),
            recorded_on: payload
                .recorded_on
                .unwrap_or_else(|| chrono::Utc::now().date_naive()),
            instrument: instrument.map(|i| i.id),
        },
    )
    .await?;
    Audit::record(
        &ctx.db,
        instance.pid,
        "instance_measure_recorded",
        caller.actor(),
        None,
    )
    .await?;
    format::json(MeasureView::of(&row))
}

/// `GET /api/instances/instruments` — the instrument catalogue: ranges,
/// screen thresholds, citations and licence status. Reference data, not
/// an assertion that any pathway uses any of them.
#[debug_handler]
async fn instrument_catalogue() -> Result<Response> {
    format::json(serde_json::json!({
        "note": "A screen is not a diagnosis: screen_at is the score at or above \
                 which a measure is reported screen_positive. A null screen_at \
                 means no threshold is defended. Check each licence_note before \
                 relying on an instrument.",
        "instruments": instruments::CATALOGUE,
    }))
}

/// `GET /api/care-pathways/{pathway}/outcomes` — outcome analytics for
/// the pathway's **closed** instances: the recorded-outcome
/// distribution (declared only; unrecorded counted separately) and,
/// per recorded measure name, the count + latest-value-per-instance
/// average (numeric measures only). Derived from what was recorded.
#[debug_handler]
async fn outcomes(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pathway): Path<String>,
) -> Result<Response> {
    let template = PathwayModel::find_by_pid(&ctx.db, &pathway)
        .await
        .map_err(|_| Error::NotFound)?;
    let granted = access::pathway_access(&ctx, &caller, Action::Read, template.pid).await?;
    let instances = pathway_instances::Model::cohort(&ctx.db, template.pid, None, None).await?;
    let mut outcome_dist: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut closed = 0usize;
    for instance in &instances {
        if rules::is_terminal(&instance.status) {
            closed += 1;
            let key = instance
                .outcome
                .clone()
                .unwrap_or_else(|| "not_recorded".to_string());
            *outcome_dist.entry(key).or_default() += 1;
        }
    }
    // Per-measure: count + average of each instance's latest numeric value.
    let instance_pids: Vec<Uuid> = instances.iter().map(|i| i.pid).collect();
    let mut measure_summary: Vec<serde_json::Value> = Vec::new();
    if !instance_pids.is_empty() {
        let mut measures = instance_measures::Model::for_instances(&ctx.db, &instance_pids).await?;
        // A masked caller's aggregate must not carry what the single
        // read withholds.
        measures.retain(|m| !(granted.masked && access::withheld_when_masked(m)));
        // (name) → per-instance latest (recorded_on, value)
        let mut latest: std::collections::BTreeMap<
            (String, Uuid),
            (chrono::NaiveDate, Option<f64>),
        > = std::collections::BTreeMap::new();
        let mut names: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for measure in &measures {
            names.insert(measure.name.clone());
            let key = (measure.name.clone(), measure.instance_pid);
            let entry = latest
                .entry(key)
                .or_insert((measure.recorded_on, measure.value_numeric));
            if measure.recorded_on >= entry.0 {
                *entry = (measure.recorded_on, measure.value_numeric);
            }
        }
        for name in &names {
            let values: Vec<f64> = latest
                .iter()
                .filter(|((n, _), _)| n == name)
                .filter_map(|(_, (_, v))| *v)
                .collect();
            #[allow(clippy::cast_precision_loss)] // display average
            let average = if values.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::json!(values.iter().sum::<f64>() / values.len() as f64)
            };
            measure_summary.push(serde_json::json!({
                "name": name,
                "instances_with_measure": latest.iter().filter(|((n, _), _)| n == name).count(),
                "latest_value_average": average,
            }));
        }
    }
    format::json(serde_json::json!({
        "as_of": chrono::Utc::now(),
        "pathway": { "pid": template.pid, "name": template.name },
        "note": "outcome distribution over closed instances (declared outcomes only; \
                 unrecorded counted separately); measure averages use each instance's \
                 latest numeric value",
        "closed_instances": closed,
        "outcome_distribution": outcome_dist,
        "measure_summary": measure_summary,
    }))
}

/// Instance-scoped routes (prefix `/api/instances`).
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/instances")
        .add("/caseload", get(caseload))
        .add("/overdue-reviews", get(overdue_reviews))
        .add("/stalled", get(stalled))
        .add("/care-team-load", get(care_team_load))
        .add("/instruments", get(instrument_catalogue))
        .add("/{pid}", get(get_instance))
        .add("/{pid}/status", post(set_status))
        .add("/{pid}/review", post(record_review))
        .add("/{pid}/urgency", post(set_urgency))
        .add("/{pid}/tier", post(set_tier))
        .add("/{pid}/team", post(add_team_member))
        .add("/{pid}/events", post(add_event))
        .add("/{pid}/measures", post(record_measure))
        .add("/{pid}/steps/{step}/complete", post(complete_step))
}

/// Pathway-scoped instance routes (prefix `/api/care-pathways`), added
/// before the registry's `/{pid}` capture so the literal sub-paths win.
pub fn pathway_routes() -> Routes {
    Routes::new()
        .prefix("/api/care-pathways")
        .add("/{pathway}/instances", post(enroll))
        .add("/{pathway}/instances", get(list_for_pathway))
        .add("/{pathway}/cohort", get(cohort))
        .add("/{pathway}/outcomes", get(outcomes))
}
