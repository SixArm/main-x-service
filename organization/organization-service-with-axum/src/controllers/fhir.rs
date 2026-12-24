//! HL7 FHIR R5 endpoints for the `Organization` resource.
//!
//! The mounted Axum surface backing `/fhir/Organization` (read / create /
//! update / delete / search) plus `/fhir/metadata` (the
//! `CapabilityStatement`), per the family contract
//! ([`agents/share/fhir.md`](../../../../agents/share/fhir.md)). Handlers
//! return an Axum `Response` directly (not axa's `Result`) so every
//! response carries `application/fhir+json` and every non-2xx body is a
//! FHIR `OperationOutcome` (§5). Conversions bridge the wire ⇄ stored
//! `organization_matcher::Organization` DTO via [`crate::fhir`]; writes
//! reuse the same model helpers, audit trail, and event stream as the
//! native REST controller (§8). These routes sit behind the blanket
//! auth+ABAC guard (`/fhir/*` is not on the public allow-list).

use authentication_verifier::Action;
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
use sqlx::{Postgres, Transaction};

use crate::auth::MaybeAuthUser;
use crate::fhir::resources::{FhirBundle, FhirOperationOutcome, FhirOrganization};
use crate::fhir::search::FhirOrgSearchParams;
use crate::fhir::{from_fhir_organization, to_fhir_organization};
use crate::metrics::Metrics;
use crate::models::ModelError;
use crate::models::organizations::Model as OrgModel;
use crate::streaming;

/// Max active rows scanned per FHIR search (in-memory filter, mirroring
/// the native `check-duplicates` scan model; beyond this, candidates are
/// silently missed — see `organizations::CHECK_DUPLICATES_SCAN_CAP`).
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

/// The answer when a record could not be loaded: `500` when the database
/// failed, `404` for an id that is unknown, deleted, or not an id.
fn lookup_failed(id: &str, err: &ModelError) -> Response {
    if let ModelError::Sqlx(e) = err {
        return fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "exception",
            e.to_string(),
        );
    }
    fhir_error(
        StatusCode::NOT_FOUND,
        "not-found",
        format!("Organization/{id} not found"),
    )
}

/// A refused record-level decision as an `OperationOutcome`: `login` with
/// no valid token, `forbidden` when the policy says no.
fn record_refusal((status, reason): (StatusCode, String)) -> Response {
    let code = if status == StatusCode::UNAUTHORIZED {
        "login"
    } else {
        "forbidden"
    };
    fhir_error(status, code, reason)
}

/// Lock the organization a FHIR write names and take the record-level
/// decision its REST write takes (UPD-2), on the row the write then
/// relies on: the open transaction and that row, or the
/// `OperationOutcome` to answer with.
#[allow(clippy::result_large_err)]
async fn lock_for_write(
    ctx: &AppContext,
    caller: &MaybeAuthUser,
    action: Action,
    id: &str,
) -> std::result::Result<(Transaction<'static, Postgres>, OrgModel), Response> {
    let failed = |e: ModelError| {
        fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "exception",
            e.to_string(),
        )
    };
    let (txn, model) = OrgModel::lock(&ctx.db, id)
        .await
        .map_err(|e| lookup_failed(id, &e))?;
    let org = model.to_org().map_err(failed)?;
    crate::auth::authorize_record_write(caller, action, &org).map_err(record_refusal)?;
    Ok((txn, model))
}

/// `GET /fhir/Organization/{id}` — render a stored organization as a FHIR
/// `Organization`, or a `404` `OperationOutcome` when the id is unknown.
async fn read(
    Path(id): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Response {
    let model = match OrgModel::find_by_pid(&ctx.db, &id).await {
        Ok(model) => model,
        Err(e) => return lookup_failed(&id, &e),
    };
    let org = match model.to_org() {
        Ok(org) => org,
        Err(e) => {
            return fhir_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "exception",
                e.to_string(),
            );
        }
    };
    // The same record-level decision `GET /api/organizations/{pid}` takes
    // (ORG-T6, `agents/share/fhir.md` §8): a denial is the REST read's
    // `403` (`401` with no token), and a `mask` obligation serves the
    // masked record. A no-op with ORGANIZATION_REQUIRE_AUTH off.
    let obligations = match crate::auth::authorize_record(
        &caller,
        Action::Read,
        &crate::auth::organization_resource_attrs(&org),
    ) {
        Ok(obligations) => obligations,
        Err(refusal) => return record_refusal(refusal),
    };
    let org = if crate::auth::is_masked(&obligations) {
        crate::privacy::mask_organization(&org)
    } else {
        org
    };
    let resource = to_fhir_organization(
        &org,
        &model.pid.to_string(),
        model.active,
        Some(model.updated_at.to_rfc3339()),
    );
    fhir_json(StatusCode::OK, &resource)
}

/// `POST /fhir/Organization` — create from a FHIR `Organization` payload.
/// `201` with the created resource + `Location`; `400` on unparseable or
/// invalid FHIR. Audits + emits a `Created` event like the native path.
/// The native validation a FHIR write must pass, as `POST` / `PUT
/// /api/organizations` do (`agents/share/fhir.md` §2): each problem as one
/// issue of a `422` `processing` outcome. Without it a FHIR write skipped
/// the required-name and identifier rules and the SEC-M1 input-size caps.
fn validation_refusal(org: &organization_matcher::Organization) -> Option<Response> {
    let problems = crate::validation::problems(org);
    (!problems.is_empty()).then(|| {
        fhir_json(
            StatusCode::UNPROCESSABLE_ENTITY,
            &FhirOperationOutcome::errors("processing", &problems),
        )
    })
}

async fn create(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    body: axum::body::Bytes,
) -> Response {
    let fhir: FhirOrganization = match serde_json::from_slice(&body) {
        Ok(f) => f,
        Err(e) => {
            return fhir_error(
                StatusCode::BAD_REQUEST,
                "structure",
                format!("invalid FHIR JSON: {e}"),
            );
        }
    };
    let org = match from_fhir_organization(&fhir) {
        Ok(org) => org,
        Err(msg) => return fhir_error(StatusCode::BAD_REQUEST, "invalid", msg),
    };
    if let Some(refused) = validation_refusal(&org) {
        return refused;
    }
    // Write + `Created` event, atomic under the active transport (shares
    // the native controller's transport-aware path).
    let model = match streaming::create_and_emit(&ctx.db, &org, caller.actor()).await {
        Ok(m) => m,
        Err(e) => {
            return fhir_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "exception",
                e.to_string(),
            );
        }
    };
    Metrics::global().organization_created_total.inc();
    // Audit is written by `streaming::create_and_emit` (atomic under outbox).
    let pid = model.pid.to_string();
    let resource = to_fhir_organization(&org, &pid, true, Some(model.updated_at.to_rfc3339()));
    match serde_json::to_vec(&resource) {
        Ok(bytes) => fhir_response(
            StatusCode::CREATED,
            bytes,
            Some(format!("Organization/{pid}")),
        ),
        Err(e) => fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "exception",
            e.to_string(),
        ),
    }
}

/// `PUT /fhir/Organization/{id}` — replace from a FHIR payload. `200` with
/// the updated resource; `404` unknown id; `400` invalid FHIR. Audits +
/// emits an `Updated` event.
async fn update(
    Path(id): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    body: axum::body::Bytes,
) -> Response {
    let fhir: FhirOrganization = match serde_json::from_slice(&body) {
        Ok(f) => f,
        Err(e) => {
            return fhir_error(
                StatusCode::BAD_REQUEST,
                "structure",
                format!("invalid FHIR JSON: {e}"),
            );
        }
    };
    let org = match from_fhir_organization(&fhir) {
        Ok(org) => org,
        Err(msg) => return fhir_error(StatusCode::BAD_REQUEST, "invalid", msg),
    };
    if let Some(refused) = validation_refusal(&org) {
        return refused;
    }
    let (txn, model) = match lock_for_write(&ctx, &caller, Action::Write, &id).await {
        Ok(locked) => locked,
        Err(refused) => return refused,
    };
    // Replace + `Updated` event, atomic under the active transport.
    let updated = match streaming::update_and_emit(&ctx.db, txn, model, &org, caller.actor()).await
    {
        Ok(m) => m,
        Err(e) => {
            return fhir_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "exception",
                e.to_string(),
            );
        }
    };
    Metrics::global().organization_updated_total.inc();
    // Audit is written by `streaming::update_and_emit` (atomic under outbox).
    let resource = to_fhir_organization(
        &org,
        &updated.pid.to_string(),
        updated.active,
        Some(updated.updated_at.to_rfc3339()),
    );
    fhir_json(StatusCode::OK, &resource)
}

/// `DELETE /fhir/Organization/{id}` — soft-delete. `204` no body; `404`
/// unknown id. Audits + emits a `Deleted` event.
async fn remove(
    Path(id): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Response {
    let (txn, model) = match lock_for_write(&ctx, &caller, Action::Delete, &id).await {
        Ok(locked) => locked,
        Err(refused) => return refused,
    };
    // Soft-delete + `Deleted` event + audit, atomic under the active
    // transport (audit is written by `streaming::delete_and_emit`).
    if let Err(e) = streaming::delete_and_emit(&ctx.db, txn, model, caller.actor()).await {
        return fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "exception",
            e.to_string(),
        );
    }
    Metrics::global().organization_deleted_total.inc();
    fhir_response(StatusCode::NO_CONTENT, Vec::new(), None)
}

/// `GET /fhir/Organization?<params>` — a `searchset` `Bundle` of matching
/// organizations. Supported params: see [`FhirOrgSearchParams`].
///
/// A text-bearing param (`name` / `address` / `address-city` /
/// `address-postalcode` / `identifier`) is resolved through the Tantivy
/// index (ORG-T5) — the same tokenised full-text field set the native
/// `/search` endpoint queries — rather than the capped in-memory Postgres
/// scan this used to run: an index hit is not bounded by row count the
/// way a `LIMIT`-then-filter scan is. [`FhirOrgSearchParams::matches`]
/// still runs on every candidate the index returns, unchanged, so the
/// precise per-field semantics (`address-city` only matches locality,
/// etc.) are exactly as before — the index only replaces *retrieval*,
/// never the authoritative filter. A request with no text-bearing param
/// (bare `_id`, or no params at all) falls back to the same capped scan
/// as before — there is no text to search on, so there is nothing for
/// the index to narrow.
async fn search(
    Query(params): Query<FhirOrgSearchParams>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Response {
    let query_text = params
        .name
        .as_deref()
        .or(params.address.as_deref())
        .or(params.address_city.as_deref())
        .or(params.address_postalcode.as_deref())
        .or(params.identifier.as_deref());

    let rows = if let Some(q) = query_text {
        let Some(engine) = crate::search::engine() else {
            return fhir_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "exception",
                "the search index is unavailable, so this search cannot be resolved",
            );
        };
        // A generous candidate ceiling, not a result-count cap: `matches`
        // below narrows to the specific field the caller asked about, so
        // more candidates than `params.limit()` may be needed to fill a
        // page. Reuses `FHIR_SEARCH_SCAN_CAP` as that ceiling rather than
        // inventing a second constant for the same "generous but bounded"
        // role the fallback scan already names.
        let pids = match engine.search(
            q,
            usize::try_from(FHIR_SEARCH_SCAN_CAP).unwrap_or(usize::MAX),
        ) {
            Ok(pids) => pids,
            Err(e) => {
                return fhir_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "exception",
                    e.to_string(),
                );
            }
        };
        match OrgModel::find_by_pids(
            &ctx.db,
            &crate::controllers::organizations::parse_pids(&pids),
        )
        .await
        {
            Ok(rows) => rows,
            Err(e) => {
                return fhir_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "exception",
                    e.to_string(),
                );
            }
        }
    } else {
        match OrgModel::list(&ctx.db, FHIR_SEARCH_SCAN_CAP).await {
            Ok(rows) => {
                if rows.len() as u64 == FHIR_SEARCH_SCAN_CAP {
                    tracing::warn!(
                        cap = FHIR_SEARCH_SCAN_CAP,
                        "fhir search fallback scan hit the row cap; results may be truncated \
                         (no text-bearing param to resolve through the index instead)"
                    );
                }
                rows
            }
            Err(e) => {
                return fhir_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "exception",
                    e.to_string(),
                );
            }
        }
    };
    let limit = params.limit();
    let mut resources = Vec::new();
    for model in &rows {
        let Ok(org) = model.to_org() else { continue };
        let pid = model.pid.to_string();
        // ORG-T6: a record the caller may not read is left out, so the
        // Bundle's `total` counts only what is shown; a `mask` obligation
        // serves the masked record. A masked record is matched as shown,
        // not as stored, or a search on a masked field (an address, a
        // telephone) would confirm the hidden value.
        let Some(obligations) = crate::auth::read_visibility(&caller, &org) else {
            continue;
        };
        let org = if crate::auth::is_masked(&obligations) {
            crate::privacy::mask_organization(&org)
        } else {
            org
        };
        if params.matches(&org, &pid) {
            resources.push(to_fhir_organization(
                &org,
                &pid,
                model.active,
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
                "type": "Organization",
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
                    {"name": "name", "type": "string"},
                    {"name": "address", "type": "string"},
                    {"name": "address-city", "type": "string"},
                    {"name": "address-postalcode", "type": "string"}
                ]
            }]
        }]
    });
    fhir_json(StatusCode::OK, &statement)
}

/// All FHIR routes, mounted under `/fhir`: the `Organization` resource
/// interactions + the `CapabilityStatement`. Literal `/metadata` is added
/// before the `/Organization/{id}` captures.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/fhir")
        .add("/metadata", get(metadata))
        .add("/Organization", post(create))
        .add("/Organization", get(search))
        .add("/Organization/{id}", get(read))
        .add("/Organization/{id}", put(update))
        .add("/Organization/{id}", delete(remove))
}

#[cfg(test)]
mod tests {
    use super::{ModelError, StatusCode, lookup_failed};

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
}
