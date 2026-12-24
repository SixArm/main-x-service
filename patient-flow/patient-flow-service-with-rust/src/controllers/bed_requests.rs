//! The bed-request demand queue + rule-checked allocation (spec
//! `bed-management.md`; PF-D7: the allocator advises, the operator
//! decides).

use std::collections::BTreeMap;

use authentication_verifier::Action;
use axa::extract::{Json, Path, Query};
use axa::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{ensure_valid, record_rejection, unprocessable};
use crate::auth::{self, MaybeAuthUser};
use crate::flow::allocation::{self, BedFacts, Overrides, Requirements};
use crate::flow::bed_state::{BedState, Transition};
use crate::flow::tokens;
use crate::metrics::Metrics;
use crate::models::audit_logs::Model as Audit;
use crate::models::records;
use crate::models::{bays, bed_requests, beds, wards};
use crate::streaming;
use crate::validation::Problems;

/// `POST /api/bed-requests` body.
#[derive(Debug, Deserialize)]
struct RequestPayload {
    person_ref: String,
    origin: String,
    #[serde(default)]
    target_ward_pid: Option<Uuid>,
    #[serde(default)]
    specialty: Option<String>,
    priority: String,
    #[serde(default)]
    requirements: Requirements,
}

/// `POST /api/bed-requests/{pid}/allocate` body.
#[derive(Debug, Deserialize)]
struct AllocatePayload {
    bed_pid: Uuid,
    #[serde(default)]
    override_sex: bool,
    #[serde(default)]
    override_ward_fit: bool,
    #[serde(default)]
    override_reason: Option<String>,
}

/// One ranked eligible bed in the advisory response.
#[derive(Debug, Serialize)]
struct EligibleBed {
    bed_pid: String,
    number: String,
    ward_pid: String,
    ward_code: String,
    bay_name: String,
    side_room: bool,
    right_ward: bool,
}

/// `GET /api/bed-requests` list item: the row plus its live
/// eligible-bed count (the escalation signal when zero).
#[derive(Debug, Serialize)]
struct RequestView {
    #[serde(flatten)]
    request: bed_requests::Model,
    eligible_beds: usize,
}

fn validate_request(p: &RequestPayload) -> Vec<String> {
    let mut problems = Problems::new();
    problems.require_ref("person_ref", entity_ref::EntityType::Person, &p.person_ref);
    problems.require_token("origin", tokens::REQUEST_ORIGINS, &p.origin);
    problems.require_token("priority", tokens::REQUEST_PRIORITIES, &p.priority);
    problems.cap_opt("specialty", p.specialty.as_deref());
    if let Some(sex) = p.requirements.sex.as_deref() {
        problems.require_token("requirements.sex", tokens::SEXES, sex);
    }
    problems.into_vec()
}

/// Construct [`BedFacts`] for one `(bed, bay, ward)` against one request.
/// Returns `None` if `bed.state` is not a recognised token.
fn bed_facts_for(
    request: &bed_requests::Model,
    bed: &beds::Model,
    bay: &bays::Model,
    ward: &wards::Model,
) -> Option<BedFacts> {
    let state = BedState::parse(&bed.state).ok()?;
    let ward_matches_target = request
        .target_ward_pid
        .is_none_or(|target| target == ward.pid);
    let specialty_matches = match (&request.specialty, &ward.specialty) {
        (Some(want), Some(have)) => want.eq_ignore_ascii_case(have),
        (None, _) => true,
        (Some(_), None) => false,
    };
    Some(BedFacts {
        state,
        ward_open: ward.open,
        ward_closed_to_admissions: ward.closed_to_admissions,
        bay_closed_to_admissions: bay.closed_to_admissions,
        bay_sex_designation: bay.sex_designation.clone(),
        side_room: bay.side_room,
        isolation_capable: bed.isolation_capable,
        oxygen: bed.oxygen,
        bariatric: bed.bariatric,
        ward_matches_target,
        specialty_matches,
        is_virtual: bed.is_virtual,
    })
}

/// Active topology snapshot loaded once for board/eligibility scans so
/// the demand board does not re-query wards, bays, and beds per request.
struct TopologySnapshot {
    wards: Vec<wards::Model>,
    bays: Vec<bays::Model>,
    beds: Vec<beds::Model>,
}

impl TopologySnapshot {
    async fn load(db: &sqlx::PgPool) -> Result<Self> {
        let wards = wards::Model::all_active(db).await?;
        let bays = bays::Model::all_active(db).await?;
        let beds = beds::Model::all_active(db).await?;
        Ok(Self { wards, bays, beds })
    }

    /// Drop the wards this caller may not read. A bed whose ward is not in
    /// the snapshot is neither offered nor counted.
    fn readable_by(mut self, caller: &MaybeAuthUser) -> Self {
        self.wards
            .retain(|ward| super::topology::may_read_ward(caller, ward));
        self
    }

    fn bed_facts_for(
        &self,
        request: &bed_requests::Model,
    ) -> Vec<(beds::Model, bays::Model, wards::Model, BedFacts)> {
        let mut out = Vec::new();
        for bed in &self.beds {
            let Some(bay) = self.bays.iter().find(|b| b.pid == bed.bay_pid) else {
                continue;
            };
            let Some(ward) = self.wards.iter().find(|w| w.pid == bay.ward_pid) else {
                continue;
            };
            let Some(facts) = bed_facts_for(request, bed, bay, ward) else {
                continue;
            };
            out.push((bed.clone(), bay.clone(), ward.clone(), facts));
        }
        out
    }

    fn eligible_count(&self, request: &bed_requests::Model) -> usize {
        let requirements: Requirements =
            serde_json::from_value(request.requirements.clone()).unwrap_or_default();
        self.beds
            .iter()
            .filter(|bed| {
                let Some(bay) = self.bays.iter().find(|b| b.pid == bed.bay_pid) else {
                    return false;
                };
                let Some(ward) = self.wards.iter().find(|w| w.pid == bay.ward_pid) else {
                    return false;
                };
                bed_facts_for(request, bed, bay, ward).is_some_and(|facts| {
                    allocation::breaches(&facts, &requirements, Overrides::default()).is_empty()
                })
            })
            .count()
    }
}

/// The ranked eligible beds for a request (no overrides applied —
/// this is the advisory list), in the wards the caller may read.
async fn eligible_for(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    request: &bed_requests::Model,
) -> Result<Vec<EligibleBed>> {
    let requirements: Requirements =
        serde_json::from_value(request.requirements.clone()).unwrap_or_default();
    let topology = TopologySnapshot::load(db).await?.readable_by(caller);
    let mut hits: Vec<_> = topology
        .bed_facts_for(request)
        .into_iter()
        .filter(|(_, _, _, facts)| {
            allocation::breaches(facts, &requirements, Overrides::default()).is_empty()
        })
        .collect();
    hits.sort_by_key(|(_, _, _, facts)| allocation::rank_key(facts, &requirements));
    Ok(hits
        .into_iter()
        .map(|(bed, bay, ward, facts)| EligibleBed {
            bed_pid: bed.pid.to_string(),
            number: bed.number,
            ward_pid: ward.pid.to_string(),
            ward_code: ward.code,
            bay_name: bay.name,
            side_room: facts.side_room,
            right_ward: facts.ward_matches_target,
        })
        .collect())
}

/// Resource attributes for an existing bed request together with its
/// optional target ward.
async fn request_attrs(
    db: &sqlx::PgPool,
    request: &bed_requests::Model,
) -> BTreeMap<String, Vec<String>> {
    if !auth::require_auth() {
        return BTreeMap::new();
    }
    let ward = match request.target_ward_pid {
        Some(ward_pid) => wards::Model::find_active(db, ward_pid).await.ok(),
        None => None,
    };
    auth::bed_request_resource_attrs_with_ward(request, ward.as_ref())
}

/// Resource attributes for an inbound `POST /api/bed-requests` payload.
fn create_request_attrs(
    payload: &RequestPayload,
    ward: Option<&wards::Model>,
) -> BTreeMap<String, Vec<String>> {
    let mut attrs = ward.map_or_else(BTreeMap::new, auth::ward_resource_attrs);
    if let Some(spec) = payload
        .specialty
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let spec = spec.to_ascii_lowercase();
        let entry = attrs.entry("specialty".to_string()).or_default();
        if !entry.contains(&spec) {
            entry.push(spec);
        }
    }
    attrs.insert("status".to_string(), vec!["open".to_string()]);
    attrs.insert("priority".to_string(), vec![payload.priority.clone()]);
    attrs.insert("origin".to_string(), vec![payload.origin.clone()]);
    attrs
}

/// Authorize allocation against both the bed request's target ward and
/// the destination ward.
async fn authorize_allocate(
    txn: &mut sqlx::PgConnection,
    caller: &MaybeAuthUser,
    request: &bed_requests::Model,
    ward: &wards::Model,
) -> Result<()> {
    if !auth::require_auth() {
        return Ok(());
    }
    let loaded_target = match request.target_ward_pid {
        Some(tw) if tw != ward.pid => wards::Model::find_active(&mut *txn, tw).await.ok(),
        _ => None,
    };
    let target_ward = match request.target_ward_pid {
        Some(tw) if tw == ward.pid => Some(ward),
        Some(_) => loaded_target.as_ref(),
        None => None,
    };
    auth::authorize_record_write(
        caller,
        &auth::bed_request_resource_attrs_with_ward(request, target_ward),
    )
    .map_err(record_rejection)?;
    auth::authorize_record_write(caller, &auth::ward_resource_attrs(ward))
        .map_err(record_rejection)?;
    Ok(())
}

/// `POST /api/bed-requests`.
#[debug_handler]
async fn create(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(payload): Json<RequestPayload>,
) -> Result<Response> {
    ensure_valid(&validate_request(&payload))?;
    let target_ward = match payload.target_ward_pid {
        Some(ward_pid) => Some(records::find_ward(&ctx.db, ward_pid).await?),
        None => None,
    };
    if auth::require_auth() {
        let attrs = create_request_attrs(&payload, target_ward.as_ref());
        auth::authorize_record_write(&caller, &attrs).map_err(record_rejection)?;
    }
    let mut txn = ctx.db.begin().await?;
    let row = bed_requests::Model::insert(
        &mut *txn,
        &bed_requests::NewBedRequest {
            pid: Uuid::new_v4(),
            person_ref: &payload.person_ref,
            origin: &payload.origin,
            target_ward_pid: payload.target_ward_pid,
            specialty: payload.specialty.as_deref(),
            priority: &payload.priority,
            requirements: serde_json::to_value(&payload.requirements).unwrap_or_default(),
            requested_at: chrono::Utc::now().into(),
        },
    )
    .await?;
    Audit::record(
        &mut *txn,
        "bed_request",
        row.pid,
        "created",
        caller.actor(),
        None,
    )
    .await?;
    streaming::emit_on(
        &mut *txn,
        "bed_request",
        "bed_request_created",
        &row.pid.to_string(),
        &row.priority,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    Metrics::global().bed_request_created_total.inc();
    format::json(serde_json::json!({ "pid": row.pid.to_string() }))
}

/// `GET /api/bed-requests?status=open` — the demand board, priority
/// then wait order, each with its live eligible-bed count. Requests the
/// caller may not read are left out. A request holds nothing the masked
/// views hide (no name, alert or note), so a `mask` obligation changes
/// nothing here.
#[derive(Debug, Deserialize)]
struct ListParams {
    #[serde(default)]
    status: Option<String>,
}

#[debug_handler]
async fn list(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Query(params): Query<ListParams>,
) -> Result<Response> {
    let status = params.status.unwrap_or_else(|| "open".to_string());
    let mut rows = bed_requests::Model::with_status(&ctx.db, &status).await?;
    let topology = if rows.iter().any(|r| r.status == "open") {
        Some(TopologySnapshot::load(&ctx.db).await?)
    } else {
        None
    };
    if auth::require_auth() && !rows.is_empty() {
        let ward_list = if topology.is_some() {
            None
        } else {
            Some(wards::Model::all_active(&ctx.db).await?)
        };
        let wards_slice = topology
            .as_ref()
            .map(|snap| snap.wards.as_slice())
            .or(ward_list.as_deref())
            .unwrap_or(&[]);
        rows.retain(|request| {
            let ward = request
                .target_ward_pid
                .and_then(|wp| wards_slice.iter().find(|w| w.pid == wp));
            auth::authorize_record(
                &caller,
                Action::Read,
                &auth::bed_request_resource_attrs_with_ward(request, ward),
            )
            .is_ok()
        });
    }
    // The count is of the beds `eligible` would list to this caller.
    let topology = topology.map(|snap| snap.readable_by(&caller));
    let mut views = Vec::with_capacity(rows.len());
    for request in rows {
        let eligible = if request.status == "open" {
            topology
                .as_ref()
                .map_or(0, |snap| snap.eligible_count(&request))
        } else {
            0
        };
        views.push(RequestView {
            request,
            eligible_beds: eligible,
        });
    }
    // Priority order: emergency, urgent, routine; then longest wait.
    let weight = |p: &str| match p {
        "emergency" => 0_u8,
        "urgent" => 1,
        _ => 2,
    };
    views.sort_by(|a, b| {
        weight(&a.request.priority)
            .cmp(&weight(&b.request.priority))
            .then(a.request.requested_at.cmp(&b.request.requested_at))
    });
    format::json(views)
}

/// `GET /api/bed-requests/{pid}/eligible` — the ranked advisory list.
#[debug_handler]
async fn eligible(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let request = records::find_bed_request(&ctx.db, records::parse_pid(&pid)?).await?;
    auth::authorize_record(
        &caller,
        Action::Read,
        &request_attrs(&ctx.db, &request).await,
    )
    .map_err(record_rejection)?;
    if request.status != "open" {
        return Err(unprocessable(&format!("request is {}", request.status)));
    }
    format::json(eligible_for(&ctx.db, &caller, &request).await?)
}

/// `POST /api/bed-requests/{pid}/allocate` — reserve a chosen bed for
/// the request. Rule-checked; rules 2/5 overridable with a recorded
/// reason (audited — a reportable governance event).
#[debug_handler]
async fn allocate(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
    Json(payload): Json<AllocatePayload>,
) -> Result<Response> {
    if (payload.override_sex || payload.override_ward_fit)
        && payload
            .override_reason
            .as_deref()
            .is_none_or(|r| r.trim().is_empty())
    {
        return Err(unprocessable(
            "override_reason is required when overriding a rule",
        ));
    }
    let request_pid = records::parse_pid(&pid)?;
    let mut txn = ctx.db.begin().await?;
    // Canonical lock order: lock `bed_requests` first, then `beds`.
    // Re-read status and placement facts inside the transaction so two
    // concurrent allocations of one request cannot both reserve a bed.
    let request = bed_requests::Model::lock_active(&mut *txn, request_pid)
        .await?
        .ok_or(Error::NotFound)?;
    if request.status != "open" {
        return Err(unprocessable(&format!("request is {}", request.status)));
    }
    let bed = beds::Model::lock_active(&mut *txn, payload.bed_pid)
        .await?
        .ok_or(Error::NotFound)?;
    let bay = records::find_bay(&mut *txn, bed.bay_pid).await?;
    let ward = records::find_ward(&mut *txn, bay.ward_pid).await?;
    authorize_allocate(&mut txn, &caller, &request, &ward).await?;
    let facts = bed_facts_for(&request, &bed, &bay, &ward)
        .ok_or_else(|| unprocessable("bed has an invalid state"))?;
    let requirements: Requirements =
        serde_json::from_value(request.requirements.clone()).unwrap_or_default();
    let overrides = Overrides {
        sex: payload.override_sex,
        ward_fit: payload.override_ward_fit,
    };
    let breaches = allocation::breaches(&facts, &requirements, overrides);
    if !breaches.is_empty() {
        return Err(unprocessable(&format!("bed ineligible: {breaches:?}")));
    }
    let outcome = super::topology::apply_transition(&bed, &Transition::Allocate)?;
    super::topology::persist_outcome(&mut txn, bed, &outcome, caller.actor()).await?;
    let row = bed_requests::Model::allocate(&mut *txn, request.id, payload.bed_pid)
        .await?
        .ok_or_else(|| unprocessable("request is no longer open"))?;
    let snapshot = serde_json::json!({
        "bed_pid": payload.bed_pid.to_string(),
        "override_sex": payload.override_sex,
        "override_ward_fit": payload.override_ward_fit,
        "override_reason": payload.override_reason,
    });
    Audit::record(
        &mut *txn,
        "bed_request",
        request_pid,
        "bed_request_allocated",
        caller.actor(),
        Some(snapshot),
    )
    .await?;
    streaming::emit_on(
        &mut *txn,
        "bed_request",
        "bed_request_allocated",
        &request_pid.to_string(),
        &row.priority,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(row)
}

/// `POST /api/bed-requests/{pid}/cancel` — cancel an open/allocated
/// request; an allocated bed is released back to available.
#[debug_handler]
async fn cancel(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let request_pid = records::parse_pid(&pid)?;
    let mut txn = ctx.db.begin().await?;
    // Canonical lock order: lock `bed_requests` first, then `beds`.
    let request = bed_requests::Model::lock_active(&mut *txn, request_pid)
        .await?
        .ok_or(Error::NotFound)?;
    if auth::require_auth() {
        let target_ward = match request.target_ward_pid {
            Some(tw) => wards::Model::find_active(&mut *txn, tw).await.ok(),
            None => None,
        };
        auth::authorize_record_write(
            &caller,
            &auth::bed_request_resource_attrs_with_ward(&request, target_ward.as_ref()),
        )
        .map_err(record_rejection)?;
    }
    if !matches!(request.status.as_str(), "open" | "allocated") {
        return Err(unprocessable(&format!("request is {}", request.status)));
    }
    if let Some(bed_pid) = request.allocated_bed_pid {
        let bed = beds::Model::lock_active(&mut *txn, bed_pid).await?;
        if let Some(bed) = bed
            && bed.state == "reserved"
        {
            let outcome = super::topology::apply_transition(&bed, &Transition::Release)?;
            super::topology::persist_outcome(&mut txn, bed, &outcome, caller.actor()).await?;
        }
    }
    let row = bed_requests::Model::resolve(
        &mut *txn,
        request.id,
        "cancelled",
        chrono::Utc::now().into(),
    )
    .await?
    .ok_or_else(|| unprocessable("request can no longer be cancelled"))?;
    Audit::record(
        &mut *txn,
        "bed_request",
        request_pid,
        "bed_request_cancelled",
        caller.actor(),
        None,
    )
    .await?;
    streaming::emit_on(
        &mut *txn,
        "bed_request",
        "bed_request_cancelled",
        &request_pid.to_string(),
        &row.priority,
        caller.actor(),
        None,
    )
    .await?;
    txn.commit().await?;
    format::json(row)
}

/// The bed-request routes.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api")
        .add("/bed-requests", post(create))
        .add("/bed-requests", get(list))
        .add("/bed-requests/{pid}/eligible", get(eligible))
        .add("/bed-requests/{pid}/allocate", post(allocate))
        .add("/bed-requests/{pid}/cancel", post(cancel))
}
