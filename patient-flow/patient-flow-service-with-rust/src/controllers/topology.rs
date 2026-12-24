//! Topology CRUD: sites, wards, bays, beds — plus the bed
//! state-transition endpoint (`POST /api/beds/{pid}/state`).
//!
//! Every mutation runs on one transaction: the row change, its audit
//! entry, and (under the `outbox` transport) its event share a commit
//! boundary (PF-D9).

use std::collections::BTreeMap;

use authentication_verifier::Action;
use axa::extract::{Json, Path};
use axa::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{ensure_valid, record_rejection, unprocessable};
use crate::auth::{self, MaybeAuthUser};
use crate::flow::bed_state::{self, BedContext, BedState, Transition};
use crate::flow::tokens;
use crate::metrics::Metrics;
use crate::models::audit_logs::Model as Audit;
use crate::models::records;
use crate::models::{bays, bed_requests, beds, sites, stays, wards};
use crate::streaming;
use crate::validation::Problems;

/// `POST /api/sites` body.
#[derive(Debug, Deserialize)]
struct SitePayload {
    name: String,
    #[serde(default)]
    place_ref: Option<String>,
    #[serde(default)]
    organization_ref: Option<String>,
}

/// `POST /api/wards` body.
#[derive(Debug, Deserialize)]
struct WardPayload {
    site_pid: Uuid,
    name: String,
    code: String,
    kind: String,
    #[serde(default)]
    specialty: Option<String>,
    #[serde(default = "default_true")]
    open: bool,
    #[serde(default)]
    escalation: bool,
    #[serde(default)]
    closed_to_admissions: bool,
    #[serde(default)]
    place_ref: Option<String>,
}

/// `POST /api/bays` body.
#[derive(Debug, Deserialize)]
struct BayPayload {
    ward_pid: Uuid,
    name: String,
    sex_designation: String,
    #[serde(default)]
    side_room: bool,
    #[serde(default)]
    closed_to_admissions: bool,
}

/// `POST /api/beds` body.
#[allow(clippy::struct_excessive_bools)] // bed attributes are independent flags
#[derive(Debug, Deserialize)]
struct BedPayload {
    bay_pid: Uuid,
    number: String,
    #[serde(default)]
    isolation_capable: bool,
    #[serde(default)]
    oxygen: bool,
    #[serde(default)]
    bariatric: bool,
    #[serde(default)]
    r#virtual: bool,
}

/// `POST /api/beds/{pid}/state` body: one state-machine transition.
#[derive(Debug, Deserialize)]
struct TransitionPayload {
    /// `allocate` | `release` | `clean_start` | `clean_complete` |
    /// `close` | `reopen`. (`admit`/`vacate` happen only through the
    /// stay endpoints.)
    transition: String,
    /// Closure reason (required for `close`).
    #[serde(default)]
    reason: Option<String>,
    /// Whether a completed clean was the confirmed deep clean.
    #[serde(default)]
    deep_clean_done: bool,
}

/// A `{pid}` reference response.
#[derive(Debug, Serialize)]
struct PidRef {
    pid: String,
}

const fn default_true() -> bool {
    true
}

fn validate_site(p: &SitePayload) -> Vec<String> {
    let mut problems = Problems::new();
    problems.require_text("name", &p.name);
    problems.ref_opt(
        "place_ref",
        entity_ref::EntityType::Place,
        p.place_ref.as_deref(),
    );
    problems.ref_opt(
        "organization_ref",
        entity_ref::EntityType::Organization,
        p.organization_ref.as_deref(),
    );
    problems.into_vec()
}

fn validate_ward(p: &WardPayload) -> Vec<String> {
    let mut problems = Problems::new();
    problems.require_text("name", &p.name);
    problems.require_text("code", &p.code);
    problems.require_token("kind", tokens::WARD_KINDS, &p.kind);
    problems.cap_opt("specialty", p.specialty.as_deref());
    problems.ref_opt(
        "place_ref",
        entity_ref::EntityType::Place,
        p.place_ref.as_deref(),
    );
    problems.into_vec()
}

fn validate_bay(p: &BayPayload) -> Vec<String> {
    let mut problems = Problems::new();
    problems.require_text("name", &p.name);
    problems.require_token(
        "sex_designation",
        tokens::SEX_DESIGNATIONS,
        &p.sex_designation,
    );
    problems.into_vec()
}

fn validate_bed(p: &BedPayload) -> Vec<String> {
    let mut problems = Problems::new();
    problems.require_text("number", &p.number);
    problems.into_vec()
}

/// Generate the `lock_*` helper: the active row with this `pid`, locked
/// on `txn`, else [`Error::NotFound`]. A deletion and the creation of a
/// child both take it, so a child cannot be added to a deleted parent.
macro_rules! lock_parent {
    ($fn_name:ident, $module:ident) => {
        async fn $fn_name(txn: &mut sqlx::PgConnection, pid: Uuid) -> Result<$module::Model> {
            $module::Model::lock_active(txn, pid)
                .await?
                .ok_or(Error::NotFound)
        }
    };
}

lock_parent!(lock_site, sites);
lock_parent!(lock_ward, wards);
lock_parent!(lock_bay, bays);

/// `POST /api/sites`. A site is above every ward, so the decision has no
/// ward attributes.
#[debug_handler]
async fn create_site(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(payload): Json<SitePayload>,
) -> Result<Response> {
    ensure_valid(&validate_site(&payload))?;
    auth::authorize_record_write(&caller, &BTreeMap::new()).map_err(record_rejection)?;
    let mut txn = ctx.db.begin().await?;
    let row = sites::Model::insert(
        &mut *txn,
        &sites::NewSite {
            pid: Uuid::new_v4(),
            name: &payload.name,
            place_ref: payload.place_ref.as_deref(),
            organization_ref: payload.organization_ref.as_deref(),
        },
    )
    .await?;
    Audit::record(&mut *txn, "site", row.pid, "created", caller.actor(), None).await?;
    streaming::emit_on(
        &mut *txn,
        "site",
        "created",
        &row.pid.to_string(),
        &row.name,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(PidRef {
        pid: row.pid.to_string(),
    })
}

/// `GET /api/sites` — active sites.
#[debug_handler]
async fn list_sites(State(ctx): State<AppContext>) -> Result<Response> {
    let rows = sites::Model::list_active(&ctx.db, 200).await?;
    format::json(rows)
}

/// `POST /api/wards` — decided on the attributes of the ward to be created.
#[debug_handler]
async fn create_ward(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(payload): Json<WardPayload>,
) -> Result<Response> {
    ensure_valid(&validate_ward(&payload))?;
    let new = wards::NewWard {
        pid: Uuid::new_v4(),
        site_pid: payload.site_pid,
        name: &payload.name,
        code: &payload.code,
        kind: &payload.kind,
        specialty: payload.specialty.as_deref(),
        open: payload.open,
        escalation: payload.escalation,
        closed_to_admissions: payload.closed_to_admissions,
        place_ref: payload.place_ref.as_deref(),
    };
    auth::authorize_record_write(&caller, &auth::new_ward_resource_attrs(&new))
        .map_err(record_rejection)?;
    let mut txn = ctx.db.begin().await?;
    lock_site(&mut txn, payload.site_pid).await?;
    let row = wards::Model::insert(&mut *txn, &new).await?;
    Audit::record(&mut *txn, "ward", row.pid, "created", caller.actor(), None).await?;
    streaming::emit_on(
        &mut *txn,
        "ward",
        "created",
        &row.pid.to_string(),
        &row.name,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(PidRef {
        pid: row.pid.to_string(),
    })
}

/// `GET /api/wards` — active wards, without those the caller may not read.
/// A ward holds nothing the masked views hide, so a `mask` obligation
/// changes nothing here, nor on the reads of one ward or bed.
#[debug_handler]
async fn list_wards(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let mut rows = wards::Model::list_active(&ctx.db, 500).await?;
    rows.retain(|ward| may_read_ward(&caller, ward));
    format::json(rows)
}

/// `GET /api/wards/{pid}`.
#[debug_handler]
async fn get_ward(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let ward = records::find_ward(&ctx.db, records::parse_pid(&pid)?).await?;
    auth::authorize_record(&caller, Action::Read, &auth::ward_resource_attrs(&ward))
        .map_err(record_rejection)?;
    format::json(ward)
}

/// `PUT /api/wards/{pid}` — update the mutable ward fields (open /
/// escalation / closed-to-admissions / name / specialty). Decided on the
/// ward as stored and as it would become, so a caller can neither take a
/// ward out of a specialty it may not write, nor put one into it.
#[derive(Debug, Deserialize)]
struct WardUpdate {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    specialty: Option<String>,
    #[serde(default)]
    open: Option<bool>,
    #[serde(default)]
    escalation: Option<bool>,
    #[serde(default)]
    closed_to_admissions: Option<bool>,
}

#[debug_handler]
async fn update_ward(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
    Json(payload): Json<WardUpdate>,
) -> Result<Response> {
    let mut problems = Problems::new();
    if let Some(name) = payload.name.as_deref() {
        problems.require_text("name", name);
    }
    problems.cap_opt("specialty", payload.specialty.as_deref());
    ensure_valid(&problems.into_vec())?;
    let mut txn = ctx.db.begin().await?;
    let ward = lock_ward(&mut txn, records::parse_pid(&pid)?).await?;
    auth::authorize_record_write(&caller, &auth::ward_resource_attrs(&ward))
        .map_err(record_rejection)?;
    let before = serde_json::to_value(&ward).ok();
    let changes = wards::WardChanges {
        name: payload.name,
        specialty: payload.specialty,
        open: payload.open,
        escalation: payload.escalation,
        closed_to_admissions: payload.closed_to_admissions,
    };
    let row = wards::Model::update(&mut *txn, ward.id, &changes).await?;
    // A refusal drops the transaction, and the update with it.
    auth::authorize_record_write(&caller, &auth::ward_resource_attrs(&row))
        .map_err(record_rejection)?;
    let snapshot = serde_json::json!({ "before": before, "ward_pid": row.pid.to_string() });
    Audit::record(
        &mut *txn,
        "ward",
        row.pid,
        "updated",
        caller.actor(),
        Some(snapshot),
    )
    .await?;
    streaming::emit_on(
        &mut *txn,
        "ward",
        "updated",
        &row.pid.to_string(),
        &row.name,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(row)
}

/// `POST /api/bays` — decided on the ward the bay is added to.
#[debug_handler]
async fn create_bay(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(payload): Json<BayPayload>,
) -> Result<Response> {
    ensure_valid(&validate_bay(&payload))?;
    let mut txn = ctx.db.begin().await?;
    let ward = lock_ward(&mut txn, payload.ward_pid).await?;
    auth::authorize_record_write(&caller, &auth::ward_resource_attrs(&ward))
        .map_err(record_rejection)?;
    let row = bays::Model::insert(
        &mut *txn,
        &bays::NewBay {
            pid: Uuid::new_v4(),
            ward_pid: payload.ward_pid,
            name: &payload.name,
            sex_designation: &payload.sex_designation,
            side_room: payload.side_room,
            closed_to_admissions: payload.closed_to_admissions,
        },
    )
    .await?;
    Audit::record(&mut *txn, "bay", row.pid, "created", caller.actor(), None).await?;
    streaming::emit_on(
        &mut *txn,
        "bay",
        "created",
        &row.pid.to_string(),
        &row.name,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(PidRef {
        pid: row.pid.to_string(),
    })
}

/// `PUT /api/bays/{pid}` — update closure / designation. Decided on the
/// bay's ward, which an update cannot change.
#[derive(Debug, Deserialize)]
struct BayUpdate {
    #[serde(default)]
    sex_designation: Option<String>,
    #[serde(default)]
    closed_to_admissions: Option<bool>,
}

#[debug_handler]
async fn update_bay(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
    Json(payload): Json<BayUpdate>,
) -> Result<Response> {
    let mut problems = Problems::new();
    problems.token_opt(
        "sex_designation",
        tokens::SEX_DESIGNATIONS,
        payload.sex_designation.as_deref(),
    );
    ensure_valid(&problems.into_vec())?;
    let mut txn = ctx.db.begin().await?;
    let bay = lock_bay(&mut txn, records::parse_pid(&pid)?).await?;
    authorize_ward_write(&mut txn, &caller, bay.ward_pid).await?;
    let row = bays::Model::update(
        &mut *txn,
        bay.id,
        payload.sex_designation.as_deref(),
        payload.closed_to_admissions,
    )
    .await?;
    Audit::record(
        &mut *txn,
        "bay",
        row.pid,
        "updated",
        caller.actor(),
        Some(serde_json::json!({ "ward_pid": row.ward_pid.to_string() })),
    )
    .await?;
    streaming::emit_on(
        &mut *txn,
        "bay",
        "updated",
        &row.pid.to_string(),
        &row.name,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(row)
}

/// `POST /api/beds` — a new bed starts `available`. Decided on the ward the
/// bed is added to.
#[debug_handler]
async fn create_bed(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(payload): Json<BedPayload>,
) -> Result<Response> {
    ensure_valid(&validate_bed(&payload))?;
    let mut txn = ctx.db.begin().await?;
    let bay = lock_bay(&mut txn, payload.bay_pid).await?;
    // A virtual slot must live on a virtual ward; a physical bed must not.
    let ward = records::find_ward(&mut *txn, bay.ward_pid).await?;
    auth::authorize_record_write(&caller, &auth::ward_resource_attrs(&ward))
        .map_err(record_rejection)?;
    if payload.r#virtual != (ward.kind == "virtual") {
        return Err(unprocessable(
            "virtual slots live on virtual wards; physical beds on physical wards",
        ));
    }
    let row = beds::Model::insert(
        &mut *txn,
        &beds::NewBed {
            pid: Uuid::new_v4(),
            bay_pid: payload.bay_pid,
            number: &payload.number,
            state: BedState::Available.token(),
            state_since: chrono::Utc::now().into(),
            isolation_capable: payload.isolation_capable,
            oxygen: payload.oxygen,
            bariatric: payload.bariatric,
            is_virtual: payload.r#virtual,
        },
    )
    .await?;
    Audit::record(&mut *txn, "bed", row.pid, "created", caller.actor(), None).await?;
    streaming::emit_on(
        &mut *txn,
        "bed",
        "created",
        &row.pid.to_string(),
        &row.number,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(PidRef {
        pid: row.pid.to_string(),
    })
}

/// `GET /api/beds/{pid}` — decided on the ward the bed is in.
#[debug_handler]
async fn get_bed(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let bed = records::find_bed(&ctx.db, records::parse_pid(&pid)?).await?;
    if auth::require_auth() {
        let bay = records::find_bay(&ctx.db, bed.bay_pid).await?;
        let ward = records::find_ward(&ctx.db, bay.ward_pid).await?;
        auth::authorize_record(&caller, Action::Read, &auth::ward_resource_attrs(&ward))
            .map_err(record_rejection)?;
    }
    format::json(bed)
}

/// `POST /api/beds/{pid}/state` — apply one bed state-machine
/// transition (spec `bed-management.md`). `admit` and `vacate` are
/// driven by the stay endpoints, not here.
#[debug_handler]
async fn bed_state(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
    Json(payload): Json<TransitionPayload>,
) -> Result<Response> {
    let transition = match payload.transition.as_str() {
        "allocate" => Transition::Allocate,
        "release" => Transition::Release,
        "clean_start" => Transition::CleanStart,
        "clean_complete" => Transition::CleanComplete {
            deep_clean_done: payload.deep_clean_done,
        },
        "close" => Transition::Close {
            reason: payload.reason.clone().unwrap_or_default(),
        },
        "reopen" => Transition::Reopen,
        "admit" | "vacate" => {
            return Err(unprocessable(
                "admit/vacate are driven by the stay endpoints",
            ));
        }
        other => return Err(unprocessable(&format!("unknown transition {other:?}"))),
    };
    let mut txn = ctx.db.begin().await?;
    let bed_pid = records::parse_pid(&pid)?;
    // Canonical lock order: bed requests first, then the bed.
    bed_requests::Model::lock_allocated_to(&mut *txn, bed_pid).await?;
    // Lock the bed row for the read-check-write (PF-D9).
    let bed = beds::Model::lock_active(&mut *txn, bed_pid)
        .await?
        .ok_or_else(|| Error::NotFound)?;
    if auth::require_auth() {
        let bay = records::find_bay(&mut *txn, bed.bay_pid).await?;
        let ward = records::find_ward(&mut *txn, bay.ward_pid).await?;
        auth::authorize_record_write(&caller, &auth::ward_resource_attrs(&ward))
            .map_err(record_rejection)?;
    }
    let outcome = apply_transition(&bed, &transition)?;
    let was_reserved = bed.state == BedState::Reserved.token();
    let row = persist_outcome(&mut txn, bed, &outcome, caller.actor()).await?;
    // A bed that stops being reserved without an admission (released or
    // closed) puts its request back in the queue.
    if was_reserved && outcome.state != BedState::Reserved {
        reopen_requests(&mut txn, bed_pid, caller.actor()).await?;
    }
    txn.commit().await?;
    Metrics::global().bed_state_changed_total.inc();
    format::json(row)
}

/// Reopen the requests allocated to a bed that is no longer reserved,
/// auditing and emitting each on `txn`.
async fn reopen_requests(
    txn: &mut sqlx::PgConnection,
    bed_pid: Uuid,
    actor: Option<&str>,
) -> Result<()> {
    for request in bed_requests::Model::reopen_allocated_to(&mut *txn, bed_pid).await? {
        Audit::record(
            &mut *txn,
            "bed_request",
            request.pid,
            "bed_request_reopened",
            actor,
            Some(serde_json::json!({ "bed_pid": bed_pid.to_string() })),
        )
        .await?;
        streaming::emit_on(
            &mut *txn,
            "bed_request",
            "bed_request_reopened",
            &request.pid.to_string(),
            &request.priority,
            actor,
            None,
        )
        .await?;
    }
    Ok(())
}

/// Run the pure state machine over a bed row.
pub(crate) fn apply_transition(
    bed: &beds::Model,
    transition: &Transition,
) -> Result<bed_state::Outcome> {
    let state = BedState::parse(&bed.state).map_err(|e| unprocessable(&e.to_string()))?;
    let ctx = BedContext {
        is_virtual: bed.is_virtual,
        deep_clean_required: bed.deep_clean_required,
    };
    bed_state::apply(state, transition, ctx).map_err(|e| unprocessable(&e.to_string()))
}

/// Persist a transition outcome: update the bed row, audit (with
/// old/new state), and emit `bed_state_changed` — all on `txn`.
pub(crate) async fn persist_outcome(
    txn: &mut sqlx::PgConnection,
    bed: beds::Model,
    outcome: &bed_state::Outcome,
    actor: Option<&str>,
) -> Result<beds::Model> {
    let old_state = bed.state.clone();
    let pid = bed.pid;
    let number = bed.number.clone();
    let row = beds::Model::set_state(
        &mut *txn,
        bed.id,
        &beds::StateChange {
            state: outcome.state.token(),
            state_since: chrono::Utc::now().into(),
            deep_clean_required: outcome.deep_clean_required,
            closure_reason: outcome.closure_reason.as_deref(),
        },
    )
    .await?;
    let detail = serde_json::json!({
        "from": old_state,
        "to": outcome.state.token(),
        "deep_clean_required": outcome.deep_clean_required,
        "closure_reason": outcome.closure_reason,
    });
    Audit::record(
        &mut *txn,
        "bed",
        pid,
        "bed_state_changed",
        actor,
        Some(detail.clone()),
    )
    .await?;
    streaming::emit_on(
        txn,
        "bed",
        "bed_state_changed",
        &pid.to_string(),
        &number,
        actor,
        Some(detail),
    )
    .await?;
    Ok(row)
}

/// Whether the caller may read this ward, masked or not. Always, with
/// enforcement off.
pub(crate) fn may_read_ward(caller: &MaybeAuthUser, ward: &wards::Model) -> bool {
    auth::authorize_record(caller, Action::Read, &auth::ward_resource_attrs(ward)).is_ok()
}

/// Take the record-level write decision against a ward, on `txn`.
async fn authorize_ward_write(
    txn: &mut sqlx::PgConnection,
    caller: &MaybeAuthUser,
    ward_pid: Uuid,
) -> Result<()> {
    if auth::require_auth() {
        let ward = records::find_ward(&mut *txn, ward_pid).await?;
        auth::authorize_record_write(caller, &auth::ward_resource_attrs(&ward))
            .map_err(record_rejection)?;
    }
    Ok(())
}

/// Audit and emit one topology deletion on `txn`.
async fn record_deleted(
    txn: &mut sqlx::PgConnection,
    entity: &str,
    pid: Uuid,
    actor: Option<&str>,
) -> Result<()> {
    Audit::record(&mut *txn, entity, pid, "deleted", actor, None).await?;
    streaming::emit_on(txn, entity, "deleted", &pid.to_string(), "", actor, None).await?;
    Ok(())
}

/// `DELETE /api/sites/{pid}` — refused while the site has a ward. A site
/// is above every ward, so the decision has no ward attributes.
#[debug_handler]
async fn delete_site(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let mut txn = ctx.db.begin().await?;
    let site = lock_site(&mut txn, records::parse_pid(&pid)?).await?;
    auth::authorize_record_write(&caller, &BTreeMap::new()).map_err(record_rejection)?;
    if wards::Model::any_active_in_site(&mut *txn, site.pid).await? {
        return Err(unprocessable("site still has wards; delete them first"));
    }
    sites::Model::soft_delete(&mut *txn, site.id, chrono::Utc::now().into()).await?;
    record_deleted(&mut txn, "site", site.pid, caller.actor()).await?;
    txn.commit().await?;
    format::empty_json()
}

/// `DELETE /api/wards/{pid}` — refused while the ward has a bay.
#[debug_handler]
async fn delete_ward(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let mut txn = ctx.db.begin().await?;
    let ward = lock_ward(&mut txn, records::parse_pid(&pid)?).await?;
    authorize_ward_write(&mut txn, &caller, ward.pid).await?;
    if !bays::Model::active_in_ward(&mut *txn, ward.pid)
        .await?
        .is_empty()
    {
        return Err(unprocessable("ward still has bays; delete them first"));
    }
    wards::Model::soft_delete(&mut *txn, ward.id, chrono::Utc::now().into()).await?;
    record_deleted(&mut txn, "ward", ward.pid, caller.actor()).await?;
    txn.commit().await?;
    format::empty_json()
}

/// `DELETE /api/bays/{pid}` — refused while the bay has a bed.
#[debug_handler]
async fn delete_bay(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let mut txn = ctx.db.begin().await?;
    let bay = lock_bay(&mut txn, records::parse_pid(&pid)?).await?;
    authorize_ward_write(&mut txn, &caller, bay.ward_pid).await?;
    if !beds::Model::active_in_bays(&mut *txn, &[bay.pid])
        .await?
        .is_empty()
    {
        return Err(unprocessable("bay still has beds; delete them first"));
    }
    bays::Model::soft_delete(&mut *txn, bay.id, chrono::Utc::now().into()).await?;
    record_deleted(&mut txn, "bay", bay.pid, caller.actor()).await?;
    txn.commit().await?;
    format::empty_json()
}

/// `DELETE /api/beds/{pid}` — refused while a patient is in the bed or it
/// is reserved for one: with the bed gone, neither a discharge nor a
/// transfer could find it.
#[debug_handler]
async fn delete_bed(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let mut txn = ctx.db.begin().await?;
    // The bed lock admissions, transfers and allocations take.
    let bed = beds::Model::lock_active(&mut *txn, records::parse_pid(&pid)?)
        .await?
        .ok_or(Error::NotFound)?;
    if auth::require_auth() {
        let bay = records::find_bay(&mut *txn, bed.bay_pid).await?;
        authorize_ward_write(&mut txn, &caller, bay.ward_pid).await?;
    }
    if bed.state == BedState::Occupied.token()
        || bed.state == BedState::Reserved.token()
        || stays::Model::bed_is_occupied(&mut *txn, bed.pid).await?
    {
        return Err(unprocessable(&format!(
            "bed is {}; a bed with a patient in it or coming to it cannot be deleted",
            bed.state
        )));
    }
    beds::Model::soft_delete(&mut *txn, bed.id, chrono::Utc::now().into()).await?;
    record_deleted(&mut txn, "bed", bed.pid, caller.actor()).await?;
    txn.commit().await?;
    format::empty_json()
}

/// The topology routes.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api")
        .add("/sites", post(create_site))
        .add("/sites", get(list_sites))
        .add("/sites/{pid}", delete(delete_site))
        .add("/wards", post(create_ward))
        .add("/wards", get(list_wards))
        .add("/wards/{pid}", get(get_ward))
        .add("/wards/{pid}", put(update_ward))
        .add("/wards/{pid}", delete(delete_ward))
        .add("/bays", post(create_bay))
        .add("/bays/{pid}", put(update_bay))
        .add("/bays/{pid}", delete(delete_bay))
        .add("/beds", post(create_bed))
        .add("/beds/{pid}", get(get_bed))
        .add("/beds/{pid}", delete(delete_bed))
        .add("/beds/{pid}/state", post(bed_state))
}
