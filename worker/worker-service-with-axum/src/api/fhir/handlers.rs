//! Axum handlers for the FHIR R5 `/fhir/Practitioner` endpoints.
//!
//! Each handler bridges the FHIR wire format and the internal model: it
//! converts with [`to_fhir_worker`] / [`from_fhir_worker`], reuses the same
//! repository and search engine as the REST API via the shared [`AppState`](crate::api::rest::state::AppState),
//! and reports errors as a FHIR [`FhirOperationOutcome`] (rather than the REST
//! RFC 9457 problem, [`crate::api::ApiProblem`]) so responses stay FHIR-conformant.
//! Every response carries `application/fhir+json`; search returns a FHIR
//! `Bundle` of type `searchset`, and `GET /fhir/metadata` returns the
//! `CapabilityStatement`. No doctests — these require a live [`AppState`](crate::api::rest::state::AppState).

use axa::client::ClientAddr;
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::Response,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{FhirOperationOutcome, FhirWorker, from_fhir_worker, to_fhir_worker};
use crate::api::rest::AppState;
use crate::api::rest::auth::{
    MaybeAuthUser, audit_context_of, authorize_record, read_visibility, worker_resource_attrs,
};
use crate::api::rest::handlers::replace_worker;
use crate::compliance::disclosure::{self, AccessContext};
use authentication_verifier::Action;

/// Builds an `application/fhir+json` [`Response`] with the given status and an
/// optional `Location` header.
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

/// Serializes `body` as a FHIR resource with the given status; a serialization
/// failure degrades to a `500` `OperationOutcome`.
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

/// A FHIR error [`Response`]: an `OperationOutcome` with one issue.
fn fhir_error(status: StatusCode, code: &str, message: &str) -> Response {
    fhir_json(status, &FhirOperationOutcome::error(code, message))
}

/// Query parameters for `GET /fhir/Practitioner`, named per the FHIR
/// search-parameter spec (`name`, `family`, `given`, `identifier`, `birthdate`,
/// `gender`, `_id`, `_lastUpdated`, `_count`) via `#[serde(rename)]`.
#[derive(Debug, Deserialize)]
pub struct FhirSearchParams {
    /// Practitioner name (any part)
    #[serde(rename = "name")]
    pub name: Option<String>,

    /// Practitioner family name
    #[serde(rename = "family")]
    pub family: Option<String>,

    /// Practitioner given name
    #[serde(rename = "given")]
    pub given: Option<String>,

    /// Business identifier
    #[serde(rename = "identifier")]
    pub identifier: Option<String>,

    /// Birth date
    #[serde(rename = "birthdate")]
    pub birth_date: Option<String>,

    /// Administrative gender
    #[serde(rename = "gender")]
    pub gender: Option<String>,

    /// Number of results
    #[serde(rename = "_count")]
    pub count: Option<usize>,
}

/// `GET /fhir/Practitioner/{id}` — returns the worker as a FHIR
/// `Practitioner`, a `not-found` outcome (`404`), or a `database-error`
/// outcome (`500`).
///
/// With `WORKER_REQUIRE_AUTH` on, the read takes the same record-level
/// decision as `GET /api/workers/{id}` (`authorize_record` over the
/// worker's resource attributes): a denial is that status as an
/// `OperationOutcome` (`401` `login`, `403` `forbidden`), and a `mask`
/// obligation returns the masked worker. With the flag off the decision
/// allows everything, as before.
pub async fn get_fhir_worker(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> Response {
    match state.worker_repository.get_by_id(&id).await {
        Ok(Some(worker)) => {
            let obligations =
                match authorize_record(&caller, Action::Read, &worker_resource_attrs(&worker)) {
                    Ok(obligations) => obligations,
                    Err((status, reason)) => {
                        let code = if status == StatusCode::UNAUTHORIZED {
                            "login"
                        } else {
                            "forbidden"
                        };
                        return fhir_error(status, code, &reason);
                    }
                };
            // Audited as `GET /api/workers/{id}` is (T-27): once the read is
            // allowed, a READ row for this worker, under `WORKER_AUDIT_READS`.
            if disclosure::record_access(
                &state.audit_log,
                "Worker",
                id,
                disclosure::action::READ,
                caller.claims().map(|c| c.sub.as_str()),
                &access,
            )
            .await
            .is_err()
            {
                return audit_unavailable();
            }
            let worker = crate::privacy::mask_worker_with_obligations(&worker, &obligations, false);
            fhir_json(StatusCode::OK, &to_fhir_worker(&worker))
        }
        Ok(None) => fhir_json(
            StatusCode::NOT_FOUND,
            &FhirOperationOutcome::not_found("Practitioner", &id.to_string()),
        ),
        Err(e) => fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database-error",
            &e.to_string(),
        ),
    }
}

/// The native validation a FHIR write must pass, as `POST` / `PUT
/// /api/workers` do (`agents/share/fhir.md` §2): each problem as one issue
/// of a `422` `processing` outcome. Without it a FHIR write skipped the
/// required-field and format rules and the SEC-M1 input-size caps.
fn validation_refusal(worker: &crate::models::Worker) -> Option<Response> {
    let errors = crate::validation::validate_worker(worker);
    (!errors.is_empty()).then(|| {
        let messages: Vec<String> = errors
            .iter()
            .map(|e| format!("{}: {}", e.field, e.message))
            .collect();
        fhir_json(
            StatusCode::UNPROCESSABLE_ENTITY,
            &FhirOperationOutcome::errors("processing", &messages),
        )
    })
}

/// `POST /fhir/Practitioner` — parses the FHIR body into the internal model
/// (`400` invalid outcome on failure), assigns a UUID if absent, persists,
/// indexes, and returns the created resource (`201`) with a `Location` header.
pub async fn create_fhir_worker(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    body: axum::body::Bytes,
) -> Response {
    let fhir_worker: FhirWorker = match serde_json::from_slice(&body) {
        Ok(f) => f,
        Err(e) => {
            return fhir_error(
                StatusCode::BAD_REQUEST,
                "structure",
                &format!("invalid FHIR JSON: {e}"),
            );
        }
    };
    match from_fhir_worker(&fhir_worker) {
        Ok(mut worker) => {
            if let Some(refused) = validation_refusal(&worker) {
                return refused;
            }
            if worker.id == Uuid::nil() {
                worker.id = Uuid::new_v4();
            }
            match state
                .worker_repository
                .create(&worker, &audit_context_of(&caller, client))
                .await
            {
                Ok(created_worker) => {
                    if let Err(e) =
                        crate::search::index_off_runtime(&state.search_engine, &created_worker)
                            .await
                    {
                        crate::metrics::METRICS
                            .worker_search_index_failures_total
                            .inc();
                        tracing::warn!("Failed to index worker in search engine: {}", e);
                    }
                    let pid = created_worker.id.to_string();
                    let resource = to_fhir_worker(&created_worker);
                    match serde_json::to_vec(&resource) {
                        Ok(bytes) => fhir_response(
                            StatusCode::CREATED,
                            bytes,
                            Some(format!("Practitioner/{pid}")),
                        ),
                        Err(e) => fhir_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "exception",
                            &e.to_string(),
                        ),
                    }
                }
                Err(e) => fhir_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database-error",
                    &e.to_string(),
                ),
            }
        }
        Err(e) => fhir_error(StatusCode::BAD_REQUEST, "invalid", &e.to_string()),
    }
}

/// A refused record-level decision, as an `OperationOutcome`.
fn refusal((status, reason): (StatusCode, String)) -> Response {
    let code = if status == StatusCode::UNAUTHORIZED {
        "login"
    } else {
        "forbidden"
    };
    fhir_error(status, code, &reason)
}

/// The record-level decision a delete takes before it touches the row, as
/// `DELETE /api/workers/{id}` takes it: load the stored worker
/// (`404` if there is none) and authorise `action` on its attributes, so a
/// `resource.*` policy holds on the FHIR surface as it does on REST
/// (security invariant 5, `agents/share/fhir.md` §8).
async fn authorize_stored_delete(
    state: &AppState,
    id: Uuid,
    caller: &MaybeAuthUser,
) -> Result<(), Box<Response>> {
    let decision: Result<(), Response> = match state.worker_repository.get_by_id(&id).await {
        Ok(Some(existing)) => {
            authorize_record(caller, Action::Delete, &worker_resource_attrs(&existing))
                .map(|_| ())
                .map_err(refusal)
        }
        Ok(None) => Err(fhir_json(
            StatusCode::NOT_FOUND,
            &FhirOperationOutcome::not_found("Practitioner", &id.to_string()),
        )),
        Err(e) => Err(fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database-error",
            &e.to_string(),
        )),
    };
    decision.map_err(Box::new)
}

/// `PUT /fhir/Practitioner/{id}` — parses the body, takes the record-level
/// decision on the stored worker (`authorize_stored_write`: `404` if
/// unknown, `403` if refused), forces the body's id to the path id, updates,
/// re-indexes, and returns the updated resource (`200`).
pub async fn update_fhir_worker(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    body: axum::body::Bytes,
) -> Response {
    let fhir_worker: FhirWorker = match serde_json::from_slice(&body) {
        Ok(f) => f,
        Err(e) => {
            return fhir_error(
                StatusCode::BAD_REQUEST,
                "structure",
                &format!("invalid FHIR JSON: {e}"),
            );
        }
    };
    match from_fhir_worker(&fhir_worker) {
        Ok(mut worker) => {
            if let Some(refused) = validation_refusal(&worker) {
                return refused;
            }
            worker.id = id;
            let ctx = audit_context_of(&caller, client);
            match replace_worker(&state, &caller, &worker, &ctx).await {
                Ok(Err(refused)) => refusal(refused),
                Ok(Ok(updated_worker)) => {
                    if let Err(e) =
                        crate::search::index_off_runtime(&state.search_engine, &updated_worker)
                            .await
                    {
                        crate::metrics::METRICS
                            .worker_search_index_failures_total
                            .inc();
                        tracing::warn!("Failed to update worker in search engine: {}", e);
                    }
                    fhir_json(StatusCode::OK, &to_fhir_worker(&updated_worker))
                }
                // Never stored, or deleted or erased by now.
                Err(crate::Error::WorkerNotFound(_)) => fhir_json(
                    StatusCode::NOT_FOUND,
                    &FhirOperationOutcome::not_found("Practitioner", &id.to_string()),
                ),
                Err(e) => fhir_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database-error",
                    &e.to_string(),
                ),
            }
        }
        Err(e) => fhir_error(StatusCode::BAD_REQUEST, "invalid", &e.to_string()),
    }
}

/// `DELETE /fhir/Practitioner/{id}` — takes the record-level decision on the
/// stored worker (`authorize_stored_write`: `404` if unknown, `403` if
/// refused), then soft-deletes it, returning `204` (empty body).
pub async fn delete_fhir_worker(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    client: ClientAddr,
) -> Response {
    if let Err(refused) = authorize_stored_delete(&state, id, &caller).await {
        return *refused;
    }
    match state
        .worker_repository
        .delete(&id, &audit_context_of(&caller, client))
        .await
    {
        Ok(()) => fhir_response(StatusCode::NO_CONTENT, Vec::new(), None),
        // Deleted or erased between the decision above and the row lock.
        Err(crate::Error::WorkerNotFound(_)) => fhir_json(
            StatusCode::NOT_FOUND,
            &FhirOperationOutcome::not_found("Practitioner", &id.to_string()),
        ),
        Err(e) => fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database-error",
            &e.to_string(),
        ),
    }
}

/// `GET /fhir/Practitioner?...` — searches by the first provided name parameter
/// (`name`, else `family`, else `given`; `400` if none), hydrates hits, and
/// returns them as a FHIR `searchset` `Bundle`. `_count` caps the page (≤100).
///
/// With `WORKER_REQUIRE_AUTH` on, each hit takes the record-level read
/// decision ([`read_visibility`]): a worker the caller may not read is left
/// out, and `total` counts only what is shown. A masked worker is kept only
/// if the query still matches its masked form (`masked_still_matches`),
/// so a search on a masked value, such as a social security number, cannot
/// confirm it.
pub async fn search_fhir_workers(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    access: AccessContext,
    Query(params): Query<FhirSearchParams>,
) -> Response {
    let search_query = if let Some(ref name) = params.name {
        name.clone()
    } else if let Some(ref family) = params.family {
        family.clone()
    } else if let Some(ref given) = params.given {
        given.clone()
    } else {
        return fhir_json(
            StatusCode::BAD_REQUEST,
            &FhirOperationOutcome::invalid("At least one search parameter is required"),
        );
    };

    let limit = params.count.unwrap_or(10).min(100);

    // Audited as `GET /api/workers/search` is (T-27): one SEARCH row against
    // the nil id, because a search discloses many records rather than one.
    if disclosure::record_access(
        &state.audit_log,
        "Worker",
        Uuid::nil(),
        disclosure::action::SEARCH,
        caller.claims().map(|c| c.sub.as_str()),
        &access,
    )
    .await
    .is_err()
    {
        return audit_unavailable();
    }

    match state.search_engine.search(&search_query, limit) {
        Ok(worker_ids) => {
            let mut fhir_entries = Vec::new();
            for worker_id_str in &worker_ids {
                let worker_id = match Uuid::parse_str(worker_id_str) {
                    Ok(id) => id,
                    Err(e) => {
                        tracing::error!("Failed to parse worker ID {}: {}", worker_id_str, e);
                        continue;
                    }
                };
                match state.worker_repository.get_by_id(&worker_id).await {
                    Ok(Some(worker)) => {
                        let Some(obligations) = read_visibility(&caller, &worker) else {
                            continue;
                        };
                        let plan =
                            authentication_verifier::MaskPlan::from_obligations(&obligations);
                        let worker = if plan.is_empty() {
                            worker
                        } else {
                            let masked = crate::privacy::mask_worker_with_plan(&worker, &plan);
                            if !masked_still_matches(&search_query, &masked) {
                                continue;
                            }
                            masked
                        };
                        let fhir_worker = to_fhir_worker(&worker);
                        fhir_entries.push(serde_json::json!({
                            "fullUrl": format!("Practitioner/{}", worker.id),
                            "resource": fhir_worker
                        }));
                    }
                    Ok(None) => {
                        tracing::warn!(
                            "Worker {} found in search index but not in database",
                            worker_id
                        );
                    }
                    Err(e) => {
                        tracing::error!("Failed to fetch worker {}: {}", worker_id, e);
                    }
                }
            }
            let bundle = serde_json::json!({
                "resourceType": "Bundle",
                "type": "searchset",
                "total": fhir_entries.len(),
                "entry": fhir_entries
            });
            fhir_json(StatusCode::OK, &bundle)
        }
        Err(e) => fhir_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "search-error",
            &e.to_string(),
        ),
    }
}

/// Lower-cased alphanumeric tokens of `text`, split as the search index's
/// default tokenizer splits.
fn search_tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
}

/// Whether every token of `query` appears in what the index would hold for
/// the already-masked `worker`: its names and its `TYPE:value` identifier
/// tokens, the fields search queries. A hit that only a masked value
/// explains, such as a search on a full social security number, is
/// refused. Fuzzy hits on a masked worker are refused too, which fails
/// closed.
fn masked_still_matches(query: &str, worker: &crate::models::Worker) -> bool {
    let mut held: std::collections::HashSet<String> = std::collections::HashSet::new();
    held.extend(search_tokens(&worker.name.family));
    for given in &worker.name.given {
        held.extend(search_tokens(given));
    }
    for id in &worker.identifiers {
        held.extend(search_tokens(&format!(
            "{}:{}",
            id.identifier_type, id.value
        )));
    }
    search_tokens(query).all(|t| held.contains(&t))
}

/// The read could not be recorded and fail-closed auditing is on, so it is
/// refused, as the REST reads refuse it: a `503` `exception` outcome.
fn audit_unavailable() -> Response {
    fhir_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "exception",
        "the access could not be recorded in the audit trail, so the read was refused",
    )
}

/// `GET /fhir/metadata` — the `CapabilityStatement` declaring exactly the
/// interactions and search parameters this service implements (fhir.md §7).
/// Kept in sync with the mounted routes (a test pins the resource type +
/// params).
pub async fn metadata() -> Response {
    let statement = serde_json::json!({
        "resourceType": "CapabilityStatement",
        "status": "active",
        "kind": "instance",
        "fhirVersion": "5.0.0",
        "format": ["application/fhir+json"],
        "rest": [{
            "mode": "server",
            "resource": [{
                "type": "Practitioner",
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
                    {"name": "family", "type": "string"},
                    {"name": "given", "type": "string"},
                    {"name": "gender", "type": "token"}
                ]
            }]
        }]
    });
    fhir_json(StatusCode::OK, &statement)
}

#[cfg(test)]
mod tests {
    use super::masked_still_matches;
    use crate::models::{Gender, HumanName, Identifier, Worker};

    fn masked_worker() -> Worker {
        let mut w = Worker::new(
            HumanName {
                use_type: None,
                family: "Quinlan".into(),
                given: vec!["Avery".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        );
        w.identifiers.push(Identifier::ssn("123-45-6789".into()));
        crate::privacy::mask_worker(&w)
    }

    /// A query a masked worker still answers by name is kept; one that only
    /// the hidden social security number explains is refused.
    #[test]
    fn a_masked_value_cannot_be_confirmed_by_search() {
        let w = masked_worker();
        assert!(masked_still_matches("Quinlan", &w));
        assert!(masked_still_matches("avery quinlan", &w));
        assert!(!masked_still_matches("123-45-6789", &w));
        assert!(!masked_still_matches("Quinlan 123456789", &w));
    }
}
