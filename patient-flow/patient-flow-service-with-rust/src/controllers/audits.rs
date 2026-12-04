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

/// Authorize reading audit rows for one `ward_pid`, loading the active
/// ward when present or falling back to its bare `ward` pid token.
async fn authorize_ward_pid(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    ward_pid: Uuid,
) -> Result<()> {
    let attrs = match wards::Model::find_active(db, ward_pid).await {
        Ok(ward) => auth::ward_resource_attrs(&ward),
        Err(_) => BTreeMap::from([("ward".to_string(), vec![ward_pid.to_string()])]),
    };
    auth::authorize_record(caller, Action::Read, &attrs).map_err(record_rejection)?;
    Ok(())
}

/// Authorize `GET /api/audits/{entity_pid}` when `PATIENT_FLOW_REQUIRE_AUTH`
/// is active: evaluate against the live record if found, else against any
/// `ward_pid` referenced by its audit snapshots (e.g. infection flags or
/// retired records), failing closed otherwise.
async fn authorize_entity_audit(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    entity_pid: Uuid,
    rows: &[Audit],
) -> Result<()> {
    if !auth::require_auth() {
        return Ok(());
    }
    if let Ok(stay) = stays::Model::find_active(db, entity_pid).await {
        let ward = match stay.ward_pid {
            Some(wp) => wards::Model::find_active(db, wp).await.ok(),
            None => None,
        };
        auth::authorize_record(
            caller,
            Action::Read,
            &auth::stay_resource_attrs_with_ward(&stay, ward.as_ref()),
        )
        .map_err(record_rejection)?;
        return Ok(());
    }
    if let Ok(ward) = wards::Model::find_active(db, entity_pid).await {
        auth::authorize_record(caller, Action::Read, &auth::ward_resource_attrs(&ward))
            .map_err(record_rejection)?;
        return Ok(());
    }
    if let Ok(req) = bed_requests::Model::find_active(db, entity_pid).await {
        let ward = match req.target_ward_pid {
            Some(wp) => wards::Model::find_active(db, wp).await.ok(),
            None => None,
        };
        auth::authorize_record(
            caller,
            Action::Read,
            &auth::bed_request_resource_attrs_with_ward(&req, ward.as_ref()),
        )
        .map_err(record_rejection)?;
        return Ok(());
    }
    if let Ok(bed) = beds::Model::find_active(db, entity_pid).await {
        let bay = records::find_bay(db, bed.bay_pid).await?;
        authorize_ward_pid(db, caller, bay.ward_pid).await?;
        return Ok(());
    }
    if let Ok(bay) = bays::Model::find_active(db, entity_pid).await {
        authorize_ward_pid(db, caller, bay.ward_pid).await?;
        return Ok(());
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
        if !rows.is_empty() {
            auth::authorize_record(caller, Action::Destructive, &BTreeMap::new())
                .map_err(record_rejection)?;
        }
        return Ok(());
    }
    for wp in ward_pids {
        authorize_ward_pid(db, caller, wp).await?;
    }
    Ok(())
}

/// `GET /api/audits/recent` — the most recent entries (cap 100).
#[debug_handler]
async fn recent(State(ctx): State<AppContext>) -> Result<Response> {
    format::json(Audit::recent(&ctx.db, 100).await?)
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
    authorize_entity_audit(&ctx.db, &caller, entity_pid, &rows).await?;
    format::json(rows)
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
    if auth::require_auth() {
        let ward = records::find_ward(&ctx.db, ward_pid).await?;
        auth::authorize_record(&caller, Action::Read, &auth::ward_resource_attrs(&ward))
            .map_err(record_rejection)?;
    }
    format::json(Audit::for_ward_since(&ctx.db, ward_pid, params.since, 200).await?)
}

/// `GET /api/events/recent` — the flat event view (memory ring under
/// the default transport; the outbox table under `outbox`).
#[debug_handler]
async fn events_recent(State(ctx): State<AppContext>) -> Result<Response> {
    if streaming::transport().is_outbox() {
        format::json(Outbox::recent(&ctx.db, 100).await?)
    } else {
        format::json(streaming::recent(100))
    }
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
