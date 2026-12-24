//! Moves API.
//!
//! `GET /api/moves` lists every recorded move event (the global audit
//! log) with an optional free-text filter. `POST /api/moves` records a
//! new move:
//!
//! 1. Posts a `MoveEvent` to the Main Event Service (audit log).
//! 2. Updates the folder's `cabinet_id` + `cabinet_path_snapshot` on the
//!    Main Thing Service.
//!
//! Either failing is a `503` (D-8); see [`crate::controllers::moves::create`].

use axa::extract::{Json, Path, Query};
use axa::prelude::*;
use axum::{
    Extension, debug_handler,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

use crate::{
    controllers::places::cabinet_label,
    main_event_service::{Client as MainEventServiceClient, RecordMove},
    main_place_service::Client as MainPlaceServiceClient,
    main_thing_service::Client as MainThingServiceClient,
    main_worker_service::Client as MainWorkerServiceClient,
    responses::{self, List},
};

/// Query parameters accepted by `GET /api/moves`.
#[derive(Debug, Deserialize, Default)]
pub struct FilterParams {
    /// Free-text filter applied client-side across patient name, folder
    /// title, NHS Number, cabinet labels, mover, and worker role. Empty
    /// or absent returns the whole log.
    pub q: Option<String>,
}

/// `GET /api/moves` — list every recorded move event (global audit log).
///
/// Fetches all move events from the Main Event Service and applies an
/// optional case-insensitive free-text filter (`q`) across the patient
/// name, folder title, NHS Number (spaces ignored on both sides),
/// cabinet labels, mover name, and worker role.
///
/// Request: query param `q` — see `FilterParams`.
/// Response: `200 OK` with a `List` of move-event views.
/// Errors: `503 Service Unavailable` if the Main Event Service is
/// unreachable.
#[debug_handler]
pub async fn index(
    Extension(events): Extension<Arc<dyn MainEventServiceClient>>,
    Query(params): Query<FilterParams>,
) -> Response {
    let q = params.q.unwrap_or_default();
    let q_lc = q.trim().to_lowercase();

    let log = match events.list_all().await {
        Ok(log) => log,
        Err(e) => {
            tracing::warn!(?e, "Main Event Service unreachable");
            return responses::service_unavailable(format!("Main Event Service unreachable: {e}"));
        }
    };
    let items: Vec<_> = log
        .moves
        .iter()
        .filter(|m| {
            if q_lc.is_empty() {
                return true;
            }
            m.patient_name.to_lowercase().contains(&q_lc)
                || m.folder_title.to_lowercase().contains(&q_lc)
                || m.nhs_number
                    .replace(' ', "")
                    .contains(&q_lc.replace(' ', ""))
                || m.from_cabinet_label.to_lowercase().contains(&q_lc)
                || m.to_cabinet_label.to_lowercase().contains(&q_lc)
                || m.moved_by.to_lowercase().contains(&q_lc)
                || m.worker_role_snapshot
                    .as_deref()
                    .is_some_and(|r| r.to_lowercase().contains(&q_lc))
        })
        .map(responses::move_event)
        .collect();

    Json(List::with_query(items, q).truncated(log.truncated)).into_response()
}

/// Request body for `POST /api/moves`.
#[derive(Debug, Deserialize)]
pub struct CreateMoveInput {
    /// UUID of the folder being moved. Must parse as a UUID and resolve
    /// to a known folder.
    pub folder_id: String,
    /// Destination cabinet UUID. Pass `null` or omit to mark "in transit".
    pub to_cabinet_id: Option<String>,
    /// Optional Main Worker Service UUID. Takes precedence over `moved_by`.
    pub worker_id: Option<String>,
    /// Free-text fallback when no `worker_id` is supplied.
    pub moved_by: Option<String>,
    /// Optional free-text reason for the move.
    pub reason: Option<String>,
}

/// `POST /api/moves` — record a folder move.
///
/// Two steps. Step 1 records a `MoveEvent` on the Main Event Service
/// (the durable audit log). Step 2 updates the folder's `cabinet_id` +
/// `cabinet_path_snapshot` on the Main Thing Service. Either failing fails
/// the request (D-8). The two are separate upstream writes with no
/// transaction across them: when step 2 fails the event stays, the folder
/// still shows its old cabinet, nothing reconciles them later, and the
/// `503` names the event and asks the caller to repeat the request. The
/// repeat records a second event and updates the folder.
///
/// Mover attribution: a `worker_id` resolves the worker's name + role from
/// the Main Worker Service and takes precedence; without one the free-text
/// `moved_by` is used, falling back to `"Unknown porter"`.
/// A `null`/omitted `to_cabinet_id` marks the folder "in transit".
///
/// Request: JSON `CreateMoveInput`.
/// Response: `201 Created` with the move-event view and a `Location:
/// /api/moves/{id}` header.
/// Errors: `422 Unprocessable Entity` for an invalid folder, cabinet or
/// worker UUID, or a cabinet or worker its service does not know; `404 Not
/// Found` if the folder does not exist; `503 Service Unavailable` if the
/// Main Thing, Main Place or Main Worker Service is unreachable (before
/// anything is written), the Main Event Service write fails, or the folder
/// update fails.
#[debug_handler]
pub async fn create(
    Extension(workers): Extension<Arc<dyn MainWorkerServiceClient>>,
    Extension(places): Extension<Arc<dyn MainPlaceServiceClient>>,
    Extension(things): Extension<Arc<dyn MainThingServiceClient>>,
    Extension(events): Extension<Arc<dyn MainEventServiceClient>>,
    Json(input): Json<CreateMoveInput>,
) -> Response {
    let mut errors: HashMap<String, String> = HashMap::new();
    let Ok(folder_id) = Uuid::parse_str(&input.folder_id) else {
        errors.insert("folder_id".into(), "Provide a valid folder UUID.".into());
        return responses::unprocessable(errors);
    };
    // `null`/empty destination means "in transit"; otherwise parse it.
    let to_cabinet_id = match input.to_cabinet_id.as_deref() {
        None | Some("") => None,
        Some(s) => {
            if let Ok(u) = Uuid::parse_str(s) {
                Some(u)
            } else {
                errors.insert(
                    "to_cabinet_id".into(),
                    "Provide a valid cabinet UUID, or null/omit to mark in transit.".into(),
                );
                return responses::unprocessable(errors);
            }
        }
    };

    let folder = match things.find_by_id(folder_id).await {
        Ok(Some(f)) => f,
        Ok(None) => return responses::not_found("Folder not found"),
        Err(e) => {
            return responses::service_unavailable(format!("Main Thing Service unreachable: {e}"));
        }
    };

    let to_cabinet_label =
        match cabinet_label(places.as_ref(), to_cabinet_id, "to_cabinet_id").await {
            Ok(label) => label,
            Err(response) => return response,
        };

    let (final_worker_id, final_name, worker_role) = match resolve_mover(
        workers.as_ref(),
        input.worker_id.as_deref(),
        input.moved_by.as_deref(),
    )
    .await
    {
        Ok(mover) => mover,
        Err(response) => return response,
    };

    // Step 1: record the audit-log event. A failure here aborts the move.
    let event = match events
        .record(RecordMove {
            folder_id: folder.id,
            patient_id: folder.patient_id,
            nhs_number: folder.nhs_number_snapshot.clone(),
            patient_name: folder.patient_name_snapshot.clone(),
            folder_title: folder.title.clone(),
            from_cabinet_id: folder.cabinet_id,
            to_cabinet_id,
            from_cabinet_label: folder
                .cabinet_path_snapshot
                .clone()
                .unwrap_or_else(|| "In transit".to_string()),
            to_cabinet_label: to_cabinet_label
                .clone()
                .unwrap_or_else(|| "In transit".to_string()),
            worker_id: final_worker_id,
            moved_by: final_name,
            worker_role_snapshot: worker_role,
            reason: input.reason.clone().filter(|s| !s.trim().is_empty()),
        })
        .await
    {
        Ok(ev) => ev,
        Err(e) => {
            return responses::service_unavailable(format!("Main Event Service write failed: {e}"));
        }
    };

    // Step 2: the folder's cabinet. Answering success without it would
    // leave the folder shown where it no longer is.
    if let Err(e) = things
        .update_cabinet(folder.id, to_cabinet_id, to_cabinet_label.clone())
        .await
    {
        tracing::warn!(?e, move_id = %event.id, "Failed to update folder cabinet on Main Thing Service");
        return responses::service_unavailable(format!(
            "Move {} was recorded but the folder's cabinet was not updated; \
             repeat the request: {e}",
            event.id
        ));
    }

    let body = responses::move_event(&event);
    // `201 Created` + `Location` header pointing at the new move event.
    let location = format!("/api/moves/{}", event.id);
    (
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(body),
    )
        .into_response()
}

/// `GET /api/moves/{id}` — show a single move event.
///
/// Fetched by id, so a move is found however long the log is.
///
/// Request: path param `id` (move-event UUID).
/// Response: `200 OK` with the move-event view.
/// Errors: `404 Not Found` if no event has that id; `503 Service
/// Unavailable` if the Main Event Service is unreachable.
#[debug_handler]
pub async fn show(
    Extension(events): Extension<Arc<dyn MainEventServiceClient>>,
    Path(id): Path<Uuid>,
) -> Response {
    match events.find(id).await {
        Ok(Some(m)) => Json(responses::move_event(&m)).into_response(),
        Ok(None) => responses::not_found("Move event not found"),
        Err(e) => {
            tracing::warn!(?e, "Main Event Service unreachable");
            responses::service_unavailable(format!("Main Event Service unreachable: {e}"))
        }
    }
}

/// Who made a move, as `(worker_id, name, role)`: the worker `worker_id`
/// names, or with no `worker_id` the typed `moved_by`, or `"Unknown porter"`.
///
/// The name is recorded for good, so a `worker_id` that cannot be resolved
/// is refused and never replaced by the typed name (D-8). Call this before
/// any upstream write.
///
/// # Errors
///
/// The response to answer with: `503` when the Main Worker Service fails,
/// `422` on `worker_id` when it is malformed or names no worker.
#[allow(clippy::result_large_err)]
pub(crate) async fn resolve_mover(
    workers: &dyn MainWorkerServiceClient,
    worker_id: Option<&str>,
    moved_by: Option<&str>,
) -> std::result::Result<(Option<Uuid>, String, Option<String>), Response> {
    let Some(worker_id) = worker_id.filter(|s| !s.is_empty()) else {
        let typed = moved_by.unwrap_or("").trim();
        let name = if typed.is_empty() {
            "Unknown porter"
        } else {
            typed
        };
        return Ok((None, name.to_string(), None));
    };
    let refuse = |message: &str| {
        responses::unprocessable(HashMap::from([(
            "worker_id".to_string(),
            message.to_string(),
        )]))
    };
    let Ok(id) = Uuid::parse_str(worker_id) else {
        return Err(refuse("Provide a valid worker UUID."));
    };
    match workers.find_by_id(id).await {
        Ok(Some(w)) => Ok((Some(w.id), w.name, w.role)),
        Ok(None) => Err(refuse("No worker with that id.")),
        Err(e) => {
            tracing::warn!(?e, "Main Worker Service unreachable");
            Err(responses::service_unavailable(format!(
                "Main Worker Service unreachable: {e}"
            )))
        }
    }
}

/// Route table for the moves controller, mounted under `/api/moves`.
///
/// `GET /` (index), `POST /` (create), `GET /{id}` (show).
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/moves")
        .add("/", get(index))
        .add("/", post(create))
        .add("/{id}", get(show))
}
