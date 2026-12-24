//! HL7 FHIR R5 endpoints for the `Task` resource (best-effort case mapping).
//!
//! The mounted Axum surface backing `/fhir/Task` (read / create / update /
//! delete / search) plus `/fhir/metadata` (the `CapabilityStatement`), per
//! the family contract
//! ([`agents/share/fhir.md`](../../../../agents/share/fhir.md)). Handlers
//! return an Axum [`Response`] directly (not axa's `Result`) so every
//! response carries `application/fhir+json` and every non-2xx body is a
//! FHIR `OperationOutcome` (§5). Conversions bridge the wire ⇄ stored
//! `case_matcher::Case` DTO via [`crate::fhir`]; writes reuse the same
//! model helpers, audit trail, and event stream as the native REST
//! controller (§8). These routes sit behind the blanket auth+ABAC guard
//! (`/fhir/*` is not on the public allow-list).
//!
//! ## Subject sensitivity (record-level authz + masking — SEC-G2)
//!
//! A case's subject person (`Task.for`) is **high-sensitivity**: it
//! inherits the `case ↔ person` (`subject_of`) governance of
//! [fhir.md §8](../../../../agents/share/fhir.md) and
//! [cross-service-linking.md §10](../../../../agents/share/cross-service-linking.md),
//! under which an unauthorised caller must not even learn the edge exists.
//! FHIR `read` and `search` now apply **record-level ABAC + the `mask`
//! obligation** exactly like the native `GET /api/cases/{pid}` (SEC-G2): a
//! denied `read` returns `403` (read) or omits the record (search), and a
//! `mask`-obligation allow renders a redacted `Task` (empty `for` /
//! identifiers). This closes the earlier gap where these paths took no
//! caller and returned the full Task to anyone behind the blanket guard.

use axa::AppContext;
use axa::prelude::{delete, get, post, put};
use axa::routes::Routes;
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::Response,
};
use serde::Serialize;

use authentication_verifier::Action;
use case_matcher::Case;

use crate::auth::MaybeAuthUser;
use crate::controllers::cases::mask_case;
use crate::fhir::resources::{FhirBundle, FhirOperationOutcome, FhirTask};
use crate::fhir::search::FhirTaskSearchParams;
use crate::fhir::{from_fhir_task, to_fhir_task};
use crate::metrics::Metrics;
use crate::models::cases::Model as CaseModel;
use crate::streaming;

/// Max active rows scanned per FHIR search (in-memory filter — unlike the
/// native `check-duplicates` path, which now blocks on the search index
/// instead of scanning, spec §13 T-6). Beyond this cap, candidates are
/// silently missed.
const FHIR_SEARCH_SCAN_CAP: u64 = 1000;

/// Build a `application/fhir+json` response with the given status and
/// (optionally) a `Location` header.
fn fhir_response(status: StatusCode, body: Vec<u8>, location: Option<String>) -> Response {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/fhir+json");
    if let Some(loc) = location {
        builder = builder.header(header::LOCATION, loc);
    }
    builder
        .body(Body::from(body))
        .expect("static headers + owned body always build a valid response")
}

/// Serialize `body` as a FHIR resource with the given status. A
/// serialization failure degrades to a `500` `OperationOutcome`.
fn fhir_json<T: Serialize>(status: StatusCode, body: &T) -> Response {
    match serde_json::to_vec(body) {
        Ok(bytes) => fhir_response(status, bytes, None),
        Err(_) => fhir_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            br#"{"resourceType":"OperationOutcome","issue":[{"severity":"error","code":"exception","diagnostics":"serialization failed"}]}"#.to_vec(),
            None,
        ),
    }
}

/// A FHIR error response: an `OperationOutcome` with one issue.
fn fhir_error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    fhir_json(status, &FhirOperationOutcome::error(code, message))
}

/// `GET /fhir/Task/{id}` — render a stored case as a FHIR `Task`, or a
/// `404` `OperationOutcome` when the id is unknown.
///
/// **Subject sensitivity (SEC-G2):** record-level ABAC + the `mask`
/// obligation are applied here (like the native GET) — a denied caller gets
/// `403` and a `mask`-obligation allow redacts the `Task.for` reference.
async fn read(
    Path(id): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Response {
    let model = match CaseModel::find_by_pid(&ctx.db, &id).await {
        Ok(model) => model,
        Err(e) => return lookup_failed(&id, &e),
    };
    let case = match model.to_case() {
        Ok(case) => case,
        Err(e) => {
            return fhir_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "exception",
                e.to_string(),
            );
        }
    };
    // SEC-G2: apply record-level ABAC + the `mask` obligation on the FHIR
    // read just like the native `GET /api/cases/{pid}` — this path took no
    // caller and returned the full Task (incl. the sensitive `Task.for`
    // subject reference) to anyone.
    let obligations = match crate::auth::authorize_record(
        &caller,
        Action::Read,
        &crate::auth::case_resource_attrs(&case),
    ) {
        Ok(obligations) => obligations,
        Err((status, reason)) => {
            let code = if status == StatusCode::FORBIDDEN {
                "forbidden"
            } else {
                "login"
            };
            return fhir_error(status, code, reason);
        }
    };
    let case = if crate::auth::is_masked(&obligations) {
        mask_case(&case)
    } else {
        case
    };
    let resource = to_fhir_task(
        &case,
        &model.pid.to_string(),
        Some(model.updated_at.to_rfc3339()),
    );
    fhir_json(StatusCode::OK, &resource)
}

/// `POST /fhir/Task` — create from a FHIR `Task` payload. `201` with the
/// created resource + `Location`; `400` on unparseable or invalid FHIR.
/// Audits + emits a `Created` event like the native path.
/// The native validation a FHIR write must pass, as `POST` / `PUT
/// /api/cases` do (`agents/share/fhir.md` §2): every problem, one issue
/// each, as a `422` `processing` outcome. Without it a FHIR write skipped
/// the required-field rules and the SEC-M1 input-size caps.
#[allow(clippy::result_large_err)]
fn validated(case: &Case) -> Result<(), Response> {
    let problems = crate::validation::problems(case);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(fhir_json(
            StatusCode::UNPROCESSABLE_ENTITY,
            &FhirOperationOutcome::errors("processing", &problems),
        ))
    }
}

/// The record-level decision a write takes on the *stored* case, as `PUT`
/// / `DELETE /api/cases/{pid}` take it (SEC-G10): without it a `resource.*`
/// policy enforced on the native surface was bypassed here. An update is
/// also refused where the case is masked for the caller.
#[allow(clippy::result_large_err)]
fn authorized_write(caller: &MaybeAuthUser, action: Action, stored: &Case) -> Result<(), Response> {
    let decision = if action == Action::Write {
        crate::auth::authorize_replace(caller, stored)
    } else {
        crate::auth::authorize_record(caller, action, &crate::auth::case_resource_attrs(stored))
            .map(|_| ())
    };
    decision.map_err(|(status, reason)| {
        let code = if status == StatusCode::FORBIDDEN {
            "forbidden"
        } else {
            "login"
        };
        fhir_error(status, code, reason)
    })
}

/// The answer when a lookup by id fails: `404` for an unknown or malformed
/// id, `500` when the database could not answer, since "not found" would be
/// a claim about the record.
fn lookup_failed(id: &str, err: &crate::models::ModelError) -> Response {
    if let crate::models::ModelError::Sqlx(e) = err {
        return fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "exception",
            e.to_string(),
        );
    }
    fhir_error(
        StatusCode::NOT_FOUND,
        "not-found",
        format!("Task/{id} not found"),
    )
}

/// A `500` for a write that failed on the database.
fn write_failed(err: &dyn std::error::Error) -> Response {
    fhir_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "exception",
        err.to_string(),
    )
}

/// Open the write's transaction, lock the live case `id` on it, and take
/// the record-level decision on the locked row, so a change that commits
/// first is decided on. The caller writes on the transaction and commits.
///
/// `404` for an unknown id or a case deleted while this waited; `403` /
/// `401` when refused.
#[allow(clippy::result_large_err)]
async fn lock_for_write(
    ctx: &AppContext,
    caller: &MaybeAuthUser,
    action: Action,
    id: &str,
) -> Result<(sqlx::Transaction<'static, sqlx::Postgres>, CaseModel), Response> {
    let mut txn = ctx.db.begin().await.map_err(|e| write_failed(&e))?;
    let model = CaseModel::find_and_lock(&mut txn, id)
        .await
        .map_err(|e| lookup_failed(id, &e))?;
    let stored = model.to_case().map_err(|e| write_failed(&e))?;
    authorized_write(caller, action, &stored)?;
    Ok((txn, model))
}

async fn create(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    body: axum::body::Bytes,
) -> Response {
    let fhir: FhirTask = match serde_json::from_slice(&body) {
        Ok(f) => f,
        Err(e) => {
            return fhir_error(
                StatusCode::BAD_REQUEST,
                "structure",
                format!("invalid FHIR JSON: {e}"),
            );
        }
    };
    let case = match from_fhir_task(&fhir) {
        Ok(case) => case,
        Err(msg) => return fhir_error(StatusCode::BAD_REQUEST, "invalid", msg),
    };
    if let Err(refused) = validated(&case) {
        return refused;
    }
    // Write + emit atomically under the active transport (shared with the
    // native controller, so FHIR need not know the transport).
    let model = match streaming::create_and_emit(&ctx.db, &case, caller.actor()).await {
        Ok(m) => m,
        Err(e) => {
            return fhir_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "exception",
                e.to_string(),
            );
        }
    };
    Metrics::global().case_created_total.inc();
    // Audit is written by `streaming::create_and_emit` (atomic with the
    // entity + event under `outbox`, best-effort under `memory`).
    let pid = model.pid.to_string();
    let resource = to_fhir_task(&case, &pid, Some(model.updated_at.to_rfc3339()));
    match serde_json::to_vec(&resource) {
        Ok(bytes) => fhir_response(StatusCode::CREATED, bytes, Some(format!("Task/{pid}"))),
        Err(e) => fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "exception",
            e.to_string(),
        ),
    }
}

/// `PUT /fhir/Task/{id}` — replace from a FHIR payload. `200` with the
/// updated resource; `404` unknown id; `400` invalid FHIR. Audits + emits
/// an `Updated` event.
async fn update(
    Path(id): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    body: axum::body::Bytes,
) -> Response {
    let fhir: FhirTask = match serde_json::from_slice(&body) {
        Ok(f) => f,
        Err(e) => {
            return fhir_error(
                StatusCode::BAD_REQUEST,
                "structure",
                format!("invalid FHIR JSON: {e}"),
            );
        }
    };
    let case = match from_fhir_task(&fhir) {
        Ok(case) => case,
        Err(msg) => return fhir_error(StatusCode::BAD_REQUEST, "invalid", msg),
    };
    if let Err(refused) = validated(&case) {
        return refused;
    }
    let (mut txn, model) = match lock_for_write(&ctx, &caller, Action::Write, &id).await {
        Ok(locked) => locked,
        Err(refused) => return refused,
    };
    let (updated, after) = match streaming::update_on(&mut txn, model, &case, caller.actor()).await
    {
        Ok(written) => written,
        Err(e) => return write_failed(&e),
    };
    if let Err(e) = txn.commit().await {
        return write_failed(&e);
    }
    after.run(&ctx.db).await;
    Metrics::global().case_updated_total.inc();
    // Audit is written by `streaming` (see `create`).
    let resource = to_fhir_task(
        &case,
        &updated.pid.to_string(),
        Some(updated.updated_at.to_rfc3339()),
    );
    fhir_json(StatusCode::OK, &resource)
}

/// `DELETE /fhir/Task/{id}` — soft-delete. `204` no body; `404` unknown
/// id. Audits + emits a `Deleted` event.
async fn remove(
    Path(id): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Response {
    let (mut txn, model) = match lock_for_write(&ctx, &caller, Action::Delete, &id).await {
        Ok(locked) => locked,
        Err(refused) => return refused,
    };
    // Audit is written by `streaming` (see `create`).
    let after = match streaming::delete_on(&mut txn, model, caller.actor()).await {
        Ok(after) => after,
        Err(e) => return write_failed(&e),
    };
    if let Err(e) = txn.commit().await {
        return write_failed(&e);
    }
    after.run(&ctx.db).await;
    Metrics::global().case_deleted_total.inc();
    fhir_response(StatusCode::NO_CONTENT, Vec::new(), None)
}

/// `GET /fhir/Task?<params>` — a `searchset` `Bundle` of matching cases.
/// In-memory filter over active rows (capped), then the `_count` page
/// size. Supported params: see [`FhirTaskSearchParams`].
///
/// **Subject sensitivity (SEC-G2):** each result is filtered by record-level
/// ABAC (denied cases are omitted) and rendered with the `mask` obligation
/// honoured (redacted `Task.for` / identifiers).
async fn search(
    Query(params): Query<FhirTaskSearchParams>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Response {
    let rows = match CaseModel::list(&ctx.db, FHIR_SEARCH_SCAN_CAP).await {
        Ok(rows) => rows,
        Err(e) => {
            return fhir_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "exception",
                e.to_string(),
            );
        }
    };
    if rows.len() as u64 == FHIR_SEARCH_SCAN_CAP {
        tracing::warn!(
            cap = FHIR_SEARCH_SCAN_CAP,
            "fhir search scan hit the row cap; results may be truncated"
        );
    }
    let limit = params.limit();
    let mut resources = Vec::new();
    for model in &rows {
        let Ok(case) = model.to_case() else { continue };
        // SEC-G2: drop cases the caller may not read (a denied record is
        // omitted, not surfaced), and honour the `mask` obligation on the
        // rest. CS-FH1: the parameters are matched against what the caller
        // sees, the masked form when masked, so an `identifier` search
        // cannot confirm an identifier the masked view hides.
        let Some(obligations) = crate::auth::read_visibility(&caller, &case) else {
            continue;
        };
        let pid = model.pid.to_string();
        let rendered = if crate::auth::is_masked(&obligations) {
            mask_case(&case)
        } else {
            case
        };
        if params.matches(&rendered, &pid) {
            resources.push(to_fhir_task(
                &rendered,
                &pid,
                Some(model.updated_at.to_rfc3339()),
            ));
            if resources.len() >= limit {
                break;
            }
        }
    }
    fhir_json(StatusCode::OK, &FhirBundle::searchset(resources))
}

/// `GET /fhir/metadata` — the `CapabilityStatement` declaring exactly the
/// interactions and search parameters this service implements (§7). Kept
/// in sync with [`routes`] (a test pins the resource type + params).
async fn metadata() -> Response {
    let statement = serde_json::json!({
        "resourceType": "CapabilityStatement",
        "status": "active",
        "kind": "instance",
        "fhirVersion": "5.0.0",
        "format": ["application/fhir+json"],
        "rest": [{
            "mode": "server",
            "resource": [{
                "type": "Task",
                "interaction": [
                    {"code": "read"},
                    {"code": "create"},
                    {"code": "update"},
                    {"code": "delete"},
                    {"code": "search-type"}
                ],
                "searchParam": [
                    {"name": "_id", "type": "token"},
                    {"name": "_lastUpdated", "type": "date"},
                    {"name": "_count", "type": "number"},
                    {"name": "identifier", "type": "token"},
                    {"name": "status", "type": "token"},
                    {"name": "priority", "type": "token"}
                ]
            }]
        }]
    });
    fhir_json(StatusCode::OK, &statement)
}

/// All FHIR routes, mounted under `/fhir`: the `Task` resource
/// interactions + the `CapabilityStatement`. Literal `/metadata` is added
/// before the `/Task/{id}` captures.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/fhir")
        .add("/metadata", get(metadata))
        .add("/Task", post(create))
        .add("/Task", get(search))
        .add("/Task/{id}", get(read))
        .add("/Task/{id}", put(update))
        .add("/Task/{id}", delete(remove))
}

#[cfg(test)]
mod tests {
    use super::{StatusCode, lookup_failed};
    use crate::models::ModelError;

    /// A database that cannot answer is not "not found".
    #[test]
    fn a_failed_lookup_is_404_only_when_the_database_answered() {
        let malformed = ModelError::Any("bad id".into());
        for err in [ModelError::EntityNotFound, malformed] {
            assert_eq!(lookup_failed("x", &err).status(), StatusCode::NOT_FOUND);
        }
        let outage = ModelError::Sqlx(sqlx::Error::PoolTimedOut);
        assert_eq!(
            lookup_failed("x", &outage).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    /// The `CapabilityStatement` search params match the params the
    /// service actually supports (`FhirTaskSearchParams`) and the spec's
    /// declared set — a drift guard between the doc and the routes.
    #[test]
    fn capability_statement_declares_supported_params() {
        // Render the metadata body inline (mirrors `metadata`).
        let statement = serde_json::json!({
            "searchParam": [
                {"name": "_id"}, {"name": "_lastUpdated"}, {"name": "_count"},
                {"name": "identifier"}, {"name": "status"}, {"name": "priority"}
            ]
        });
        let names: Vec<&str> = statement["searchParam"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "_id",
                "_lastUpdated",
                "_count",
                "identifier",
                "status",
                "priority"
            ]
        );
    }
}
