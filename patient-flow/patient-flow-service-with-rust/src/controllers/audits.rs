//! Audit + event read surface: the recent trail, the per-record
//! slice, the **ward-scoped handover query** (spec `audit.md`), and
//! the recent event stream.

use std::collections::{BTreeMap, BTreeSet};

use authentication_verifier::Action;
use axa::extract::{Path, Query};
use axa::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use super::record_rejection;
use crate::auth::{self, MaybeAuthUser};
use crate::models::audit_logs::Model as Audit;
use crate::models::event_outbox::Model as Outbox;
use crate::models::records;
use crate::models::{bays, bed_requests, beds, stays, wards};
use crate::streaming;

/// Take one record-level decision, returning whether the caller reads the
/// result masked.
fn authorize(
    caller: &MaybeAuthUser,
    action: Action,
    attrs: &BTreeMap<String, Vec<String>>,
) -> Result<bool> {
    let obligations = auth::authorize_record(caller, action, attrs).map_err(record_rejection)?;
    Ok(auth::must_mask(&obligations))
}

/// Authorize an estate-wide read. It names no ward, so only a caller who
/// may do anything destructive gets it, as for a trail with no ward.
fn authorize_estate(caller: &MaybeAuthUser) -> Result<bool> {
    authorize(caller, Action::Destructive, &BTreeMap::new())
}

/// The rows as this caller may read them (spec `auth.md`, masking).
fn redact(mut rows: Vec<Audit>, masked: bool) -> Vec<Audit> {
    if masked {
        rows.iter_mut()
            .filter_map(|row| row.snapshot.as_mut())
            .for_each(auth::mask_snapshot);
    }
    rows
}

/// Authorize reading audit rows for one `ward_pid`, loading the active
/// ward when present or falling back to its bare `ward` pid token. Returns
/// whether the caller reads them masked.
async fn authorize_ward_pid(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    ward_pid: Uuid,
) -> Result<bool> {
    let attrs = match wards::Model::find_active(db, ward_pid).await {
        Ok(ward) => auth::ward_resource_attrs(&ward),
        Err(_) => BTreeMap::from([("ward".to_string(), vec![ward_pid.to_string()])]),
    };
    authorize(caller, Action::Read, &attrs)
}

/// Authorize `GET /api/audits/{entity_pid}` when `PATIENT_FLOW_REQUIRE_AUTH`
/// is active: evaluate against the live record if found, else against any
/// `ward_pid` referenced by its audit snapshots (e.g. infection flags or
/// retired records), failing closed otherwise. Returns whether the caller
/// reads the trail masked; with several wards, one that masks is enough.
async fn authorize_entity_audit(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    entity_pid: Uuid,
    rows: &[Audit],
) -> Result<bool> {
    if !auth::require_auth() {
        return Ok(false);
    }
    if let Ok(stay) = stays::Model::find_active(db, entity_pid).await {
        let ward = match stay.ward_pid {
            Some(wp) => wards::Model::find_active(db, wp).await.ok(),
            None => None,
        };
        return authorize(
            caller,
            Action::Read,
            &auth::stay_resource_attrs_with_ward(&stay, ward.as_ref()),
        );
    }
    if let Ok(ward) = wards::Model::find_active(db, entity_pid).await {
        return authorize(caller, Action::Read, &auth::ward_resource_attrs(&ward));
    }
    if let Ok(req) = bed_requests::Model::find_active(db, entity_pid).await {
        let ward = match req.target_ward_pid {
            Some(wp) => wards::Model::find_active(db, wp).await.ok(),
            None => None,
        };
        return authorize(
            caller,
            Action::Read,
            &auth::bed_request_resource_attrs_with_ward(&req, ward.as_ref()),
        );
    }
    if let Ok(bed) = beds::Model::find_active(db, entity_pid).await {
        let bay = records::find_bay(db, bed.bay_pid).await?;
        return authorize_ward_pid(db, caller, bay.ward_pid).await;
    }
    if let Ok(bay) = bays::Model::find_active(db, entity_pid).await {
        return authorize_ward_pid(db, caller, bay.ward_pid).await;
    }
    let ward_pids: BTreeSet<Uuid> = rows
        .iter()
        .filter_map(|row| {
            row.snapshot
                .as_ref()?
                .get("ward_pid")?
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
        })
        .collect();
    if ward_pids.is_empty() {
        if rows.is_empty() {
            return Ok(false);
        }
        return authorize_estate(caller);
    }
    let mut masked = false;
    for wp in ward_pids {
        masked |= authorize_ward_pid(db, caller, wp).await?;
    }
    Ok(masked)
}

/// `GET /api/audits/recent` — the most recent entries (cap 100), across
/// every ward.
#[debug_handler]
async fn recent(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let masked = authorize_estate(&caller)?;
    format::json(redact(Audit::recent(&ctx.db, 100).await?, masked))
}

/// `GET /api/audits/{entity_pid}` — one record's trail.
#[debug_handler]
async fn for_entity(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(pid): Path<String>,
) -> Result<Response> {
    let entity_pid = records::parse_pid(&pid)?;
    let rows = Audit::for_entity(&ctx.db, entity_pid).await?;
    let masked = authorize_entity_audit(&ctx.db, &caller, entity_pid, &rows).await?;
    format::json(redact(rows, masked))
}

/// `GET /api/audits?ward=<pid>&since=<rfc3339>` — the clinical
/// handover query: everything that changed on a ward since a
/// timestamp (cap 200).
#[derive(Debug, Deserialize)]
struct HandoverParams {
    ward: String,
    since: chrono::DateTime<chrono::FixedOffset>,
}

#[debug_handler]
async fn handover(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Query(params): Query<HandoverParams>,
) -> Result<Response> {
    let ward_pid = records::parse_pid(&params.ward)?;
    let masked = if auth::require_auth() {
        let ward = records::find_ward(&ctx.db, ward_pid).await?;
        authorize(&caller, Action::Read, &auth::ward_resource_attrs(&ward))?
    } else {
        false
    };
    let rows = Audit::for_ward_since(&ctx.db, ward_pid, params.since, 200).await?;
    format::json(redact(rows, masked))
}

/// `GET /api/events/recent` — the flat event view (memory ring under
/// the default transport; the outbox table under `outbox`), across every
/// ward. An event does not say what its `name` names, and it may be the
/// patient, so a masked caller reads none.
#[debug_handler]
async fn events_recent(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let masked = authorize_estate(&caller)?;
    let mut events = if streaming::transport().is_outbox() {
        Outbox::recent(&ctx.db, 100).await?
    } else {
        streaming::recent(100)
    };
    if masked {
        for event in &mut events {
            event.name = auth::MASKED.to_string();
        }
    }
    format::json(events)
}

/// The audit/event routes.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api")
        .add("/audits/recent", get(recent))
        .add("/audits", get(handover))
        .add("/audits/{entity_pid}", get(for_entity))
        .add("/events/recent", get(events_recent))
}
