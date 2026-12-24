//! Axum handler functions for every REST endpoint, plus their
//! request/response DTOs.
//!
//! Each handler extracts [`AppState`] and the request body/query, runs the
//! relevant business logic (validation, duplicate detection, matching,
//! merging, masking, audit queries), and returns bare JSON
//! ([`ok`](crate::api::ok)) or an RFC 9457 problem
//! ([`ApiProblem`](crate::api::ApiProblem)) with the appropriate HTTP status. The `#[utoipa::path(...)]` attributes feed the
//! OpenAPI document assembled in `super::ApiDoc`; the route table that maps
//! paths to these functions lives in `super::workers_routes`.
//!
//! Handlers are not shown with runnable doctests: they require a live
//! [`AppState`] (database, search index, matcher) that cannot be constructed
//! in a doctest. Behaviour is pinned by the integration tests in `tests/`.

use crate::api::{ApiProblem, ok};
use axa::client::ClientAddr;
use axa::cursor_pagination::{CursorLimits, CursorPage, PageError};
use axa::extract::{Json, Path, Query};
use axum::extract::OriginalUri;
use axum::response::Response;
use axum::{extract::State, http::StatusCode, response::IntoResponse};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;
use uuid::Uuid;

use authentication_verifier::{Action, MaskPlan};

use super::auth::{
    AuthUser, MaybeAuthUser, audit_context_of, authorize_record, authorize_replacement,
    read_visibility, require_auth, worker_resource_attrs,
};
use super::state::AppState;
use crate::compliance::disclosure::{self, AccessContext};
use crate::models::Worker;

/// Body of the `/api/health` response: a fixed liveness probe payload.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Always `"healthy"` while the process can serve requests.
    pub status: String,
    /// Service name (`"worker-service"`), useful when probing many services.
    pub service: String,
    /// Crate version from `CARGO_PKG_VERSION`, for deploy verification.
    pub version: String,
}

/// Liveness probe: returns a static [`HealthResponse`] for orchestrators
/// (Docker/Kubernetes health checks). Performs no I/O.
#[utoipa::path(
    get,
    path = "/api/health",
    tag = "health",
    responses(
        (status = 200, description = "Service is healthy", body = HealthResponse)
    )
)]
pub async fn health_check() -> impl IntoResponse {
    Json(HealthResponse {
        status: "healthy".to_string(),
        service: "worker-service".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

/// Prometheus metrics endpoint (text-exposition format).
///
/// Renders [`crate::metrics::METRICS`] for scraping. Mounted at the
/// root (`/metrics.prom`) — not under `/api` — so a default
/// Prometheus scrape config (`metrics_path: /metrics.prom`) finds it.
#[utoipa::path(
    get,
    path = "/metrics.prom",
    tag = "observability",
    responses(
        (status = 200, description = "Prometheus text-exposition format", content_type = "text/plain; version=0.0.4; charset=utf-8")
    )
)]
pub async fn metrics_prom() -> impl IntoResponse {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            crate::metrics::CONTENT_TYPE,
        )],
        crate::metrics::METRICS.render() + &crate::outbox_metrics::scrape().await,
    )
}

/// Create-worker request body: a flattened [`Worker`], so the JSON is the
/// worker object itself rather than a nested `{ "worker": { ... } }`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateWorkerRequest {
    /// The worker to create (flattened into the top-level JSON object).
    #[serde(flatten)]
    pub worker: Worker,
}

/// Creates a worker after validation and real-time duplicate detection.
///
/// Pipeline: validate (`422` on failure) → assign a UUID if missing →
/// check duplicates (`409` with candidate matches in the problem's `errors` if any)
/// → persist via the repository → index in the search engine (a failure here
/// is logged, not fatal) → `201` with the stored worker.
#[utoipa::path(
    post,
    path = "/api/workers",
    tag = "workers",
    request_body = Worker,
    responses(
        (status = 201, description = "Worker created successfully"),
        (status = 409, description = "Potential duplicates detected"),
        (status = 422, description = "Validation error"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn create_worker(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Json(mut payload): Json<Worker>,
) -> impl IntoResponse {
    // Step 1 — validate. Required-field / format failures map to 422
    // Unprocessable Entity, joining every field error into one message so the
    // client sees all problems at once rather than one-at-a-time.
    let validation_errors = crate::validation::validate_worker(&payload);
    if !validation_errors.is_empty() {
        let error = ApiProblem::new(
            "validation",
            format!(
                "Validation failed: {}",
                validation_errors
                    .iter()
                    .map(|e| format!("{}: {}", e.field, e.message))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        );
        return error.respond(StatusCode::UNPROCESSABLE_ENTITY);
    }

    // Step 2 — assign a server-side UUID if the client did not supply one, so
    // the row (and the self-skip in dedup) has a stable identity.
    if payload.id == Uuid::nil() {
        payload.id = Uuid::new_v4();
    }

    // Step 3 — real-time duplicate detection BEFORE the insert. If any
    // candidate clears the review threshold we refuse the create with 409
    // Conflict and surface the matches in the problem's `errors` so the operator can
    // review/merge instead of silently creating a near-duplicate record.
    let duplicates = check_duplicates_internal(&state, &payload, &caller).await;
    if !duplicates.is_empty() {
        // Carry the candidate matches in the problem's `errors` so the client can
        // render them and decide whether to merge or force-create.
        let dup_response = DuplicateCheckResponse {
            has_duplicates: true,
            potential_matches: duplicates,
        };
        let details = serde_json::to_value(&dup_response).ok();
        let mut error = ApiProblem::new(
            "duplicate_detected",
            "Potential duplicate workers found. Review matches before proceeding.",
        );
        error.errors = details;
        return error.respond(StatusCode::CONFLICT);
    }

    // Step 4 — persist. The repository INSERT also fans out the event publish
    // and audit-log write (wired in `AppState::new`), so a successful create
    // already emitted `WorkerCreated` and an audit row.
    match state
        .worker_repository
        .create(&payload, &audit_context_of(&caller, client))
        .await
    {
        Ok(worker) => {
            // Step 5 — index in the search engine. A failure here is logged but
            // NOT fatal: the record exists in the DB and can be re-indexed
            // later, so we still return 201 rather than rolling back.
            if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &worker).await {
                crate::metrics::METRICS
                    .worker_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to index worker in search engine: {}", e);
            }

            // 201 Created with the stored worker as the body.
            ok(StatusCode::CREATED, worker)
        }
        // Another worker already holds a unique value, such as an
        // identifier's `(system, value)`.
        Err(crate::Error::Conflict(why)) => {
            ApiProblem::new("conflict", why).respond(StatusCode::CONFLICT)
        }
        Err(e) => {
            // Any other repository failure surfaces as 500 with a `DATABASE_ERROR` code.
            let error = ApiProblem::new("database_error", format!("Failed to create worker: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Default page size for `GET /api/workers`.
pub const LIST_DEFAULT_LIMIT: u64 = 10;
/// Default page size for `GET /api/workers/search`.
pub const SEARCH_DEFAULT_LIMIT: u64 = 10;
/// Default page size for `GET /api/workers/review-queue`.
pub const REVIEW_QUEUE_DEFAULT_LIMIT: u64 = 100;
/// Maximum page size allowed on any cursor-paged collection endpoint.
pub const MAX_LIMIT: u64 = 500;

const fn limits(default_limit: u64, max_limit: u64) -> CursorLimits {
    CursorLimits {
        default_limit,
        max_limit,
    }
}

fn page_of(uri: &axum::http::Uri, page_limits: CursorLimits) -> Result<CursorPage, PageError> {
    CursorPage::new(crate::cursor_key::key(), page_limits, uri)
}

fn invalid_page(error: &PageError) -> Response {
    ApiProblem::new("invalid_page", error.to_string()).respond(error.status())
}

fn with_next(page: &CursorPage, more: bool, mut response: Response) -> Response {
    if more && let Some(link) = page.next_link() {
        response
            .headers_mut()
            .insert(axum::http::header::LINK, link);
    }
    response
}

/// Query parameters for `GET /api/workers` (the plain collection list).
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct ListQuery {
    /// Page size (default: 10, max: 500; anything else is a `422`).
    /// Read from the URI by [`CursorPage::new`], declared here for the `OpenAPI` document.
    #[param(value_type = Option<u64>)]
    #[serde(default)]
    pub limit: Option<String>,

    /// Signed cursor from a previous page's `Link: rel="next"` header.
    /// Read from the URI by [`CursorPage::new`].
    #[serde(default)]
    pub cursor: Option<String>,

    /// Mask sensitive data in response
    #[serde(default)]
    pub mask_sensitive: bool,
}

/// Body of a successful `GET /api/workers` response.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ListResponse {
    /// The workers on this page (masked if `mask_sensitive` was set).
    pub workers: Vec<Worker>,
    /// Count of workers in this page (not the global total — whether more
    /// follow is answered by the `Link: rel="next"` header).
    pub total: usize,
}

/// List every active worker, database-backed and paginated by signed cursor.
///
/// This is the genuine "enumerate the collection" endpoint — deliberately
/// **not** built on the Tantivy search index the way `/workers/search` is.
/// A search index can legitimately drift from the database (deletes that
/// predate a given index generation, a dev index directory that outlives a
/// database reset, …), so `list_workers` instead pages the repository
/// directly ([`crate::db::repositories::WorkerRepository::list_active`],
/// ordered by `id` for stable pagination) — its answer is only ever as
/// stale as the database itself. Returns `200` with a `Link: rel="next"`
/// header while more rows follow (`agents/share/restful.md`), and SEC-G3
/// per-record masking/concealment applies to every returned row.
#[utoipa::path(
    get,
    path = "/api/workers",
    tag = "workers",
    params(ListQuery),
    responses(
        (status = 200, description = "Page of active workers", body = ListResponse),
        (status = 422, description = "Invalid limit or cursor"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn list_workers(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<ListQuery>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    let page = match page_of(&uri, limits(LIST_DEFAULT_LIMIT, MAX_LIMIT)) {
        Ok(page) => page,
        Err(refused) => return invalid_page(&refused),
    };

    // A list is a collection read, same disclosure posture as search
    // (recorded against the nil id — it discloses many records, not one).
    if disclosure::record_access(
        &state.audit_log,
        "Worker",
        Uuid::nil(),
        disclosure::action::LIST,
        caller.claims().map(|c| c.sub.as_str()),
        &access,
    )
    .await
    .is_err()
    {
        return audit_unavailable();
    }

    match state
        .worker_repository
        .list_active(page.limit().saturating_add(1), page.offset())
        .await
    {
        Ok(rows) => {
            // Decide `more_follow` before record-level visibility concealment
            // so a hidden row never prematurely terminates the cursor walk.
            let (rows, more_follow) = page.split(rows);
            // SEC-G3: each row through the caller's read visibility, as
            // `GET /api/workers/{id}` decides it.
            let workers: Vec<Worker> = rows
                .into_iter()
                .filter_map(|worker| {
                    shown(
                        &worker,
                        read_visibility(&caller, &worker).as_deref(),
                        params.mask_sensitive,
                    )
                })
                .collect();
            let response = ListResponse {
                total: workers.len(),
                workers,
            };
            with_next(&page, more_follow, ok(StatusCode::OK, response))
        }
        Err(e) => {
            let error = ApiProblem::new("database_error", format!("Failed to list workers: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Fetches a single worker by UUID. `200` with the record, `404` if no
/// active worker has that id, `500` on a database error.
#[utoipa::path(
    get,
    path = "/api/workers/{id}",
    tag = "workers",
    params(
        ("id" = Uuid, Path, description = "Worker UUID")
    ),
    responses(
        (status = 200, description = "Worker found"),
        (status = 404, description = "Worker not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_worker(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    match state.worker_repository.get_by_id(&id).await {
        Ok(Some(worker)) => {
            // Record-level ABAC: gate the read on the record's attributes;
            // honour a `mask` obligation by masking.
            match authorize_record(&caller, Action::Read, &worker_resource_attrs(&worker)) {
                Ok(obligations) => {
                    // Audited only once authorization has allowed the read:
                    // a denied request disclosed nothing, and recording it
                    // would pollute the §164.528 accounting with accesses
                    // that never happened.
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
                    let body =
                        crate::privacy::mask_worker_with_obligations(&worker, &obligations, false);
                    ok(StatusCode::OK, body)
                }
                Err((status, reason)) => ApiProblem::new("forbidden", reason).respond(status),
            }
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Worker with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve worker: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Replace the stored worker `worker.id` names, once `caller` may
/// ([`authorize_replacement`]). The decision is on the row this locks and
/// then writes, so an edit committing in between cannot change what it was
/// about. The inner error is the refusal.
///
/// # Errors
///
/// [`crate::Error::WorkerNotFound`] if the worker is not live, or a database
/// error. Nothing is written then, nor on a refusal.
pub(crate) async fn replace_worker(
    state: &AppState,
    caller: &MaybeAuthUser,
    worker: &Worker,
    ctx: &crate::db::AuditContext,
) -> crate::Result<Result<Worker, (StatusCode, String)>> {
    let mut txn = state.db.begin().await?;
    let stored = crate::db::repositories::lock_live(&mut txn, worker.id).await?;
    if let Err(refusal) = authorize_replacement(caller, &stored) {
        return Ok(Err(refusal));
    }
    let repo = &state.worker_repository;
    let (saved, after) = repo.update_on(&mut txn, worker, ctx).await?;
    txn.commit().await?;
    repo.after_commit(after).await;
    Ok(Ok(saved))
}

/// Updates an existing worker. Validates the payload (`422` on failure),
/// forces the body's `id` to match the path id, persists the update, and
/// refreshes the search index (index failure is logged, not fatal).
#[utoipa::path(
    put,
    path = "/api/workers/{id}",
    tag = "workers",
    params(
        ("id" = Uuid, Path, description = "Worker UUID")
    ),
    request_body = Worker,
    responses(
        (status = 200, description = "Worker updated successfully"),
        (status = 403, description = "Policy denied writing this record, or masks any of it for the caller"),
        (status = 404, description = "Worker not found"),
        (status = 422, description = "Validation error"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn update_worker(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Json(mut payload): Json<Worker>,
) -> impl IntoResponse {
    // Validate
    let validation_errors = crate::validation::validate_worker(&payload);
    if !validation_errors.is_empty() {
        let error = ApiProblem::new(
            "validation",
            format!(
                "Validation failed: {}",
                validation_errors
                    .iter()
                    .map(|e| format!("{}: {}", e.field, e.message))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        );
        return error.respond(StatusCode::UNPROCESSABLE_ENTITY);
    }

    // Force the body's id to the path id so the URL is authoritative and a
    // mismatched body id cannot retarget a different record.
    payload.id = id;

    let ctx = audit_context_of(&caller, client);
    match replace_worker(&state, &caller, &payload, &ctx).await {
        Ok(Err((status, reason))) => ApiProblem::new("forbidden", reason).respond(status),
        Ok(Ok(worker)) => {
            // Refresh the search index; index failure is logged, not fatal
            // (the DB is the source of truth), so we still return 200.
            if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &worker).await {
                crate::metrics::METRICS
                    .worker_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to update worker in search engine: {}", e);
            }

            ok(StatusCode::OK, worker)
        }
        Err(crate::Error::Conflict(why)) => {
            ApiProblem::new("conflict", why).respond(StatusCode::CONFLICT)
        }
        // Never stored, or deleted or erased by now.
        Err(crate::Error::WorkerNotFound(_)) => {
            ApiProblem::new("not_found", format!("Worker with id '{id}' not found"))
                .respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error = ApiProblem::new("database_error", format!("Failed to update worker: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Soft-deletes a worker (marks inactive; the row is retained for audit)
/// and removes it from the search index. Returns `204 No Content`.
#[utoipa::path(
    delete,
    path = "/api/workers/{id}",
    tag = "workers",
    params(
        ("id" = Uuid, Path, description = "Worker UUID")
    ),
    responses(
        (status = 204, description = "Worker deleted successfully"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn delete_worker(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    client: ClientAddr,
) -> impl IntoResponse {
    // Record-level ABAC on the stored record before deleting.
    match state.worker_repository.get_by_id(&id).await {
        Ok(Some(worker)) => {
            if let Err((status, reason)) =
                authorize_record(&caller, Action::Delete, &worker_resource_attrs(&worker))
            {
                return ApiProblem::new("forbidden", reason).respond(status);
            }
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Worker with id '{id}' not found"));
            return error.respond(StatusCode::NOT_FOUND);
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve worker: {e}"));
            return error.respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }

    // The repository `delete` is a soft delete (marks the row inactive); the
    // row is retained for the audit trail rather than physically removed.
    match state
        .worker_repository
        .delete(&id, &audit_context_of(&caller, client))
        .await
    {
        Ok(()) => {
            // Drop the worker from the search index so it stops appearing in
            // results; index failure is logged, not fatal.
            if let Err(e) =
                crate::search::delete_off_runtime(&state.search_engine, &id.to_string()).await
            {
                crate::metrics::METRICS
                    .worker_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to delete worker from search engine: {}", e);
            }

            // 204 No Content — success with an empty body.
            StatusCode::NO_CONTENT.into_response()
        }
        // Deleted or erased between the read above and the row lock.
        Err(crate::Error::WorkerNotFound(_)) => {
            let error = ApiProblem::new("not_found", format!("Worker with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error = ApiProblem::new("database_error", format!("Failed to delete worker: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Query parameters for `/workers/search` (full-text + cursor pagination + masking).
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct SearchQuery {
    /// Search query string
    pub q: String,

    /// Page size (default: 10, max: 500; anything else is a `422`).
    /// Read from the URI by [`CursorPage::new`], declared here for `OpenAPI`.
    #[param(value_type = Option<u64>)]
    #[serde(default)]
    pub limit: Option<String>,

    /// Signed cursor from a previous page's `Link: rel="next"` header.
    /// Read from the URI by [`CursorPage::new`].
    #[serde(default)]
    pub cursor: Option<String>,

    /// Use fuzzy search
    #[serde(default)]
    pub fuzzy: bool,

    /// Use phonetic (Soundex) search
    #[serde(default)]
    pub phonetic: bool,

    /// Mask sensitive data in response
    #[serde(default)]
    pub mask_sensitive: bool,
}

/// Body of a successful `/workers/search` response.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResponse {
    /// The workers on this page (already masked if `mask_sensitive` was set).
    pub workers: Vec<Worker>,
    /// Number of workers returned on this page (i.e. `workers.len()`).
    pub total: usize,
    /// The query string that was searched, echoed back.
    pub query: String,
}

/// Full-text worker search with signed cursor pagination and optional masking.
#[utoipa::path(
    get,
    path = "/api/workers/search",
    tag = "search",
    params(SearchQuery),
    responses(
        (status = 200, description = "Search results", body = SearchResponse),
        (status = 422, description = "Invalid limit or cursor"),
        (status = 500, description = "Search error")
    )
)]
pub async fn search_workers(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<SearchQuery>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    // Observed when it drops, on every way out.
    let _timer = crate::metrics::METRICS
        .worker_search_duration_seconds
        .start_timer();
    let page = match page_of(&uri, limits(SEARCH_DEFAULT_LIMIT, MAX_LIMIT)) {
        Ok(page) => page,
        Err(refused) => return invalid_page(&refused),
    };

    // A search is a collection read: recorded against the nil id, because
    // it disclosed many records rather than one, and attributing it to any
    // single worker would corrupt that worker's §164.528 accounting.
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

    let page_offset = usize::try_from(page.offset()).unwrap_or(usize::MAX);
    let page_limit = usize::try_from(page.limit()).unwrap_or(usize::MAX);
    let total_needed = page_offset.saturating_add(page_limit).saturating_add(1);
    let worker_ids = if params.fuzzy {
        state.search_engine.fuzzy_search(&params.q, total_needed)
    } else {
        state.search_engine.search(&params.q, total_needed)
    };

    match worker_ids {
        Ok(ids) => {
            // Decide `more_follow` from the index hits before hydration/ABAC
            // so a deleted or hidden hit does not end the cursor walk early.
            let window: Vec<_> = ids
                .into_iter()
                .skip(page_offset)
                .take(page_limit.saturating_add(1))
                .collect();
            let (paginated_ids, more_follow) = page.split(window);

            // Hydrate each id from the repository (the index holds only ids).
            let mut workers = Vec::new();
            for worker_id_str in paginated_ids {
                let worker_id = match Uuid::parse_str(&worker_id_str) {
                    Ok(id) => id,
                    Err(e) => {
                        tracing::error!("Failed to parse worker ID {}: {}", worker_id_str, e);
                        continue;
                    }
                };

                match state.worker_repository.get_by_id(&worker_id).await {
                    Ok(Some(worker)) => {
                        // SEC-G3: a denied hit is omitted, a `mask`
                        // obligation masks it.
                        if let Some(shown) = shown(
                            &worker,
                            read_visibility(&caller, &worker).as_deref(),
                            params.mask_sensitive,
                        ) {
                            workers.push(shown);
                        }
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

            let response = SearchResponse {
                total: workers.len(),
                workers,
                query: params.q,
            };
            with_next(&page, more_follow, ok(StatusCode::OK, response))
        }
        Err(e) => {
            let error = ApiProblem::new("search_error", format!("Search failed: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// How an aggregate read shows one stored worker (SEC-G3), from
/// [`read_visibility`]'s answer and the client's `mask_sensitive`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResultDisposition {
    /// The caller may not read the record: omit it, so its existence is
    /// never revealed.
    Omit,
    /// Include it masked (a `mask` obligation or the client's request).
    Masked,
    /// Include the full record.
    Full,
}

/// Decide a record's disposition. `None` (denied) omits it; a `mask`
/// obligation or the client's `mask_sensitive` masks it. With
/// `WORKER_REQUIRE_AUTH` off, `read_visibility` yields `Some(vec![])`, so
/// this is "mask iff the client asked", as before SEC-G3.
pub(crate) fn search_result_disposition(
    visibility: Option<&[String]>,
    mask_sensitive: bool,
) -> ResultDisposition {
    match visibility {
        None => ResultDisposition::Omit,
        Some(obligations) => {
            if mask_sensitive || !MaskPlan::from_obligations(obligations).is_empty() {
                ResultDisposition::Masked
            } else {
                ResultDisposition::Full
            }
        }
    }
}

/// `worker` as a list or search shows it, or `None` when it is omitted.
pub(crate) fn shown(
    worker: &Worker,
    visibility: Option<&[String]>,
    mask_sensitive: bool,
) -> Option<Worker> {
    match search_result_disposition(visibility, mask_sensitive) {
        ResultDisposition::Omit => None,
        ResultDisposition::Masked => Some(crate::privacy::mask_worker_with_obligations(
            worker,
            visibility.unwrap_or(&[]),
            mask_sensitive,
        )),
        ResultDisposition::Full => Some(worker.clone()),
    }
}

/// SEC-G3 for match candidates: the stored workers a caller may see in a
/// `match`, `check-duplicates` or create-time `409` answer. A record the
/// policy denies is dropped **before** it is scored, so it never reaches a
/// match list, a count, or the decision to answer `409`. Returns the
/// readable candidates and the per-id [`MaskPlan`] for masked candidates.
pub(crate) fn readable_candidates(
    candidates: Vec<Worker>,
    visibility_of: impl Fn(&Worker) -> Option<Vec<String>>,
) -> (Vec<Worker>, std::collections::HashMap<Uuid, MaskPlan>) {
    let mut kept = Vec::with_capacity(candidates.len());
    let mut masked = std::collections::HashMap::new();
    for worker in candidates {
        let Some(obligations) = visibility_of(&worker) else {
            continue;
        };
        let plan = MaskPlan::from_obligations(&obligations);
        if !plan.is_empty() {
            masked.insert(worker.id, plan);
        }
        kept.push(worker);
    }
    (kept, masked)
}

/// One scored candidate as the caller may see it: masked according to its
/// [`MaskPlan`], with only the evidence aggregate, when `masked` holds its id (SEC-G3).
fn candidate_view(
    mut response: MatchResponse,
    masked: &std::collections::HashMap<Uuid, MaskPlan>,
) -> MatchResponse {
    if let Some(plan) = masked.get(&response.worker.id) {
        response.worker = crate::privacy::mask_worker_with_plan(&response.worker, plan);
        response.evidence = response.evidence.aggregate_only();
    }
    response
}

/// Body of `/workers/match`: the probe worker plus optional scoring controls.
#[derive(Debug, Deserialize, ToSchema)]
pub struct MatchRequest {
    /// Worker to match against existing records
    #[serde(flatten)]
    pub worker: Worker,

    /// Minimum match score threshold (0.0 to 1.0)
    #[serde(default)]
    pub threshold: Option<f64>,

    /// Maximum number of matches to return
    #[serde(default = "default_match_limit")]
    pub limit: usize,
}

/// Serde default for [`MatchRequest::limit`] when the client omits it.
fn default_match_limit() -> usize {
    10
}

/// A single scored candidate returned by the match / duplicate endpoints.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MatchResponse {
    /// The candidate worker that was scored against the probe.
    pub worker: Worker,
    /// Overall similarity score in `[0.0, 1.0]`, the `worker-matcher`
    /// engine's: renormalised over the components both workers hold, so
    /// a component either lacks is left out rather than scored `0`
    /// (spec §13 T-23).
    pub score: f64,
    /// The matcher's confidence band: `"certain"` (score ≥ 0.90),
    /// `"probable"` (≥ 0.75), else `"possible"`.
    pub quality: String,
    /// How this candidate surfaced (e.g. `"probabilistic"`,
    /// `"duplicate_detection"`, `"batch_deduplication"`).
    pub detection_method: String,
    /// The matcher's per-component scores, as an object of the components
    /// both workers hold (`given_name_score`, `date_of_birth_score`,
    /// `uk_nhs_number_score`, …). Scores only, never values.
    pub score_breakdown: Option<serde_json::Value>,
    /// How much the compared data proves, beside the score
    /// (`agents/share/match-evidence.md`): bits, contradictions and the
    /// `strength` verdict. Component names and bits only, never values.
    #[serde(default)]
    pub evidence: crate::matching::MatchEvidence,
}

impl MatchResponse {
    /// The wire form of one scored candidate.
    fn from_result(m: crate::matching::MatchResult, detection_method: &str) -> Self {
        Self {
            quality: m.quality().to_string(),
            score_breakdown: Some(m.breakdown_json()),
            score: m.score,
            detection_method: detection_method.to_string(),
            evidence: m.evidence,
            worker: m.worker,
        }
    }
}

/// Body of a successful `/workers/match` response: the scored candidates.
#[derive(Debug, Serialize, ToSchema)]
pub struct MatchResultsResponse {
    /// Candidates that met the threshold, best first, capped at `limit`.
    pub matches: Vec<MatchResponse>,
    /// Number of matches returned (i.e. `matches.len()`).
    pub total: usize,
}

/// Scores a probe worker against existing records.
///
/// Uses the search engine to fetch blocking candidates (by family name and
/// birth year), hydrates them, runs the matcher, filters by the requested
/// threshold (default 0.5), caps to `limit`, and labels each with a quality
/// bucket. This keeps scoring O(candidates) rather than O(all workers).
#[utoipa::path(
    post,
    path = "/api/workers/match",
    tag = "matching",
    request_body = MatchRequest,
    responses(
        (status = 200, description = "Match results", body = MatchResultsResponse),
        (status = 500, description = "Matching error")
    )
)]
pub async fn match_worker(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Json(payload): Json<MatchRequest>,
) -> impl IntoResponse {
    // Blocking step: narrow the universe to likely candidates so the matcher scores O(candidates) records, not every worker.
    let candidate_ids = crate::matching::blocking::candidate_ids(
        state.worker_repository.as_ref(),
        &state.search_engine,
        &payload.worker,
        100,
    )
    .await;

    match candidate_ids {
        Ok(ids) => {
            // Fetch full worker records from database
            let mut candidates = Vec::new();
            for worker_id in ids {
                match state.worker_repository.get_by_id(&worker_id).await {
                    Ok(Some(worker)) => candidates.push(worker),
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

            // SEC-G3: drop the candidates this caller may not read.
            let (candidates, masked) =
                readable_candidates(candidates, |w| read_visibility(&caller, w));

            // Run matcher on candidates, with the registry's value
            // frequencies for the evidence.
            let frequencies = state.value_frequencies();
            let match_results = match state.matcher.find_matches_with_frequencies(
                &payload.worker,
                &candidates,
                frequencies.as_ref(),
            ) {
                Ok(results) => results,
                Err(e) => {
                    let error = ApiProblem::new("match_error", format!("Matching failed: {e}"));
                    return error.respond(StatusCode::INTERNAL_SERVER_ERROR);
                }
            };

            crate::metrics::METRICS.record_match(match_results.iter().map(|m| m.score));
            // Keep only candidates at/above the requested threshold (default
            // 0.5), cap to `limit`, and label each with the matcher's
            // confidence band so the caller can triage.
            let threshold = payload.threshold.unwrap_or(0.5);
            let matches: Vec<MatchResponse> = match_results
                .into_iter()
                .filter(|m| m.score >= threshold)
                // At most the match block, however many namesakes were scored.
                .take(payload.limit.min(100))
                .map(|m| candidate_view(MatchResponse::from_result(m, "probabilistic"), &masked))
                .collect();

            let response = MatchResultsResponse {
                total: matches.len(),
                matches,
            };
            ok(StatusCode::OK, response)
        }
        Err(e) => {
            let error = ApiProblem::new("match_error", format!("Matching failed: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

// ─── Duplicate Detection ────────────────────────────────────────────────────

/// Body of `/workers/check-duplicates` (and the `409` details on create).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DuplicateCheckResponse {
    /// `true` when at least one candidate scored at or above the review
    /// threshold (0.7).
    pub has_duplicates: bool,
    /// The candidate matches above threshold, best first.
    pub potential_matches: Vec<MatchResponse>,
}

/// Shared duplicate-detection core used by [`create_worker`] (pre-insert
/// gate), [`check_duplicates`] (explicit check), and (PRO-H11) the gRPC
/// `CreateWorker` RPC — the same real-time duplicate check on every
/// surface that can create a worker. Blocks on family name +
/// birth year, skips the probe's own id, scores candidates, and returns those
/// at or above the 0.7 review threshold (capped at 10). Returns an empty vec
/// on any search/match error so a detection failure never blocks a create.
pub(crate) async fn check_duplicates_internal(
    state: &AppState,
    worker: &Worker,
    caller: &MaybeAuthUser,
) -> Vec<MatchResponse> {
    let Ok(candidate_ids) = crate::matching::blocking::candidate_ids(
        state.worker_repository.as_ref(),
        &state.search_engine,
        worker,
        50,
    )
    .await
    else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    for pid in candidate_ids {
        if pid == worker.id {
            continue; // Skip self
        }
        if let Ok(Some(found)) = state.worker_repository.get_by_id(&pid).await {
            candidates.push(found);
        }
    }

    // SEC-G3: a candidate this caller may not read neither appears nor
    // makes a create a `409`.
    let (candidates, masked) = readable_candidates(candidates, |w| read_visibility(caller, w));

    // On a matcher error, return no duplicates rather than failing the caller:
    // a detection failure must never block a create. The registry's value
    // frequencies feed the evidence only; they never change the score.
    let frequencies = state.value_frequencies();
    let Ok(match_results) =
        state
            .matcher
            .find_matches_with_frequencies(worker, &candidates, frequencies.as_ref())
    else {
        return Vec::new();
    };

    // Surface candidates at/above the 0.7 review threshold, and any whose
    // evidence is `proven` whatever its score, capped at 10 — these are what
    // `create_worker` returns in its 409 details. Proven pairs come first so
    // the cap cannot drop one; each group stays best-first.
    let mut flagged: Vec<_> = match_results
        .into_iter()
        .filter(|m| m.score >= 0.7 || m.evidence.is_proven())
        .collect();
    flagged.sort_by_key(|m| !m.evidence.is_proven());
    flagged
        .into_iter()
        .take(10)
        .map(|m| {
            candidate_view(
                MatchResponse::from_result(m, "duplicate_detection"),
                &masked,
            )
        })
        .collect()
}

/// Runs duplicate detection for a candidate worker without persisting it.
/// Always returns `200`; the body reports whether duplicates were found.
#[utoipa::path(
    post,
    path = "/api/workers/check-duplicates",
    tag = "deduplication",
    request_body = Worker,
    responses(
        (status = 200, description = "Duplicate check results", body = DuplicateCheckResponse),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn check_duplicates(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Json(worker): Json<Worker>,
) -> impl IntoResponse {
    let matches = check_duplicates_internal(&state, &worker, &caller).await;
    let response = DuplicateCheckResponse {
        has_duplicates: !matches.is_empty(),
        potential_matches: matches,
    };
    ok(StatusCode::OK, response)
}

// ─── Record Merging ─────────────────────────────────────────────────────────

/// Copies the duplicate's data into a clone of `main`, de-duping where it can,
/// and returns the merged worker plus a JSON snapshot of what was transferred.
///
/// The duplicate's primary name becomes an `Old` alias, and a `Replaces` link
/// to the duplicate is added.
fn transfer_worker_data(
    main: &Worker,
    duplicate: &Worker,
) -> (Worker, serde_json::Map<String, serde_json::Value>) {
    let mut merged = main.clone();
    let mut transferred = serde_json::Map::new();

    // Transfer identifiers not already present
    for id in &duplicate.identifiers {
        if !merged.identifiers.iter().any(|existing| {
            existing.value == id.value && existing.identifier_type == id.identifier_type
        }) {
            merged.identifiers.push(id.clone());
            let entry = transferred
                .entry("identifiers".to_string())
                .or_insert_with(|| serde_json::Value::Array(vec![]));
            if let Some(arr) = entry.as_array_mut() {
                arr.push(serde_json::to_value(id).unwrap_or_default());
            }
        }
    }

    // Transfer additional names
    for name in &duplicate.additional_names {
        merged.additional_names.push(name.clone());
    }
    // Add duplicate's primary name as an additional name (old/alias)
    let mut dup_name = duplicate.name.clone();
    dup_name.use_type = Some(crate::models::NameUse::Old);
    merged.additional_names.push(dup_name);

    // Transfer addresses not already present. An address both records
    // hold was pushed again, so every merge of two people at one address
    // left the survivor holding it twice; `Address` has no `PartialEq`, so
    // they are compared as serialized.
    for addr in &duplicate.addresses {
        let held = serde_json::to_value(addr).ok();
        if !merged
            .addresses
            .iter()
            .any(|existing| serde_json::to_value(existing).ok() == held)
        {
            merged.addresses.push(addr.clone());
        }
    }

    // Transfer contacts
    for cp in &duplicate.telecom {
        if !merged
            .telecom
            .iter()
            .any(|existing| existing.value == cp.value)
        {
            merged.telecom.push(cp.clone());
        }
    }

    // Transfer documents
    for doc in &duplicate.documents {
        if !merged.documents.iter().any(|existing| {
            existing.number == doc.number && existing.document_type == doc.document_type
        }) {
            merged.documents.push(doc.clone());
        }
    }

    // Transfer emergency contacts
    for ec in &duplicate.emergency_contacts {
        if !merged
            .emergency_contacts
            .iter()
            .any(|existing| existing.name == ec.name)
        {
            merged.emergency_contacts.push(ec.clone());
        }
    }

    // Transfer tax_id if main doesn't have one
    if merged.tax_id.is_none() && duplicate.tax_id.is_some() {
        merged.tax_id.clone_from(&duplicate.tax_id);
        transferred.insert(
            "tax_id".into(),
            serde_json::to_value(&duplicate.tax_id).unwrap_or_default(),
        );
    }

    // Add a link from main → replaces duplicate
    merged.links.push(crate::models::WorkerLink {
        other_worker_id: duplicate.id,
        link_type: crate::models::LinkType::Replaces,
    });

    (merged, transferred)
}

/// What [`merge_under_lock`] committed.
struct MergedUnderLock {
    /// The survivor as stored.
    merged: Worker,
    /// The duplicate as it stood under the lock.
    duplicate: Worker,
    /// What the fold took from the duplicate.
    transferred: serde_json::Map<String, serde_json::Value>,
}

/// Lock both records, decide on and fold them as they stand under the lock,
/// and commit the merge. An edit or a policy-relevant change committed before
/// the lock was granted is therefore folded and decided on, never overwritten
/// (UPD-3). An early return drops the transaction, which rolls it back.
async fn merge_under_lock(
    state: &AppState,
    caller: &MaybeAuthUser,
    req: &crate::models::MergeRequest,
    ctx: &crate::db::AuditContext,
) -> Result<MergedUnderLock, Response> {
    let failed = |e: &dyn std::fmt::Display| {
        ApiProblem::new("database_error", format!("Failed to merge workers: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR)
    };
    let missing = |which: &str, id: Uuid| {
        ApiProblem::new("not_found", format!("{which} worker {id} not found"))
            .respond(StatusCode::NOT_FOUND)
    };
    let mut txn = state.db.begin().await.map_err(|e| failed(&e))?;
    let (main, duplicate) = state
        .worker_repository
        .lock_for_merge(&mut txn, &req.main_worker_id, &req.duplicate_worker_id)
        .await
        .map_err(|e| failed(&e))?;
    let main = main.ok_or_else(|| missing("Main", req.main_worker_id))?;
    let duplicate = duplicate.ok_or_else(|| missing("Duplicate", req.duplicate_worker_id))?;

    // Both records are changed, so the policy must allow it on each.
    for record in [&main, &duplicate] {
        authorize_record(caller, Action::Destructive, &worker_resource_attrs(record))
            .map_err(|(status, reason)| ApiProblem::new("forbidden", reason).respond(status))?;
    }

    let (merged, transferred) = transfer_worker_data(&main, &duplicate);
    let write = crate::db::repositories::MergeWrite {
        survivor: &main,
        duplicate: &duplicate,
        merged: &merged,
    };
    let merged = state
        .worker_repository
        .merge_on(&mut txn, write, ctx)
        .await
        .map_err(|e| failed(&e))?;
    txn.commit().await.map_err(|e| failed(&e))?;
    Ok(MergedUnderLock {
        merged,
        duplicate,
        transferred,
    })
}

/// Merges a duplicate worker into a surviving main worker.
///
/// Fetches both (`404` if either is missing), copies the duplicate's
/// identifiers, names (its primary name becomes an `Old` alias), addresses,
/// contacts, documents, emergency contacts, and tax id into main (de-duping
/// where it can), adds a `Replaces` link, persists main, soft-deletes the
/// duplicate, updates the search index, publishes a `Merged` event, and
/// returns a [`crate::models::MergeRecord`] with a snapshot of transferred
/// data. Both records are locked before they are read, so the `404` also
/// answers for one a concurrent merge or delete took first. The returned
/// survivor is masked as `GET` masks it for this caller, and is `null`
/// where the policy denies the read; the transferred values are `null` where
/// the caller's read of either record is masked or denied.
#[utoipa::path(
    post,
    path = "/api/workers/merge",
    tag = "deduplication",
    request_body = crate::models::MergeRequest,
    responses(
        (status = 200, description = "Merge completed", body = crate::models::MergeResponse),
        (status = 403, description = "Policy denied merging one of these records"),
        (status = 404, description = "Worker not found"),
        (status = 500, description = "Merge error")
    )
)]
pub async fn merge_workers(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Json(req): Json<crate::models::MergeRequest>,
) -> impl IntoResponse {
    // SEC-B5: a record cannot be merged into itself. With `main ==
    // duplicate` the merge applies the survivor and then soft-deletes the
    // same id, so the record is gone. Refused before any read, as person,
    // course and the controller-style services already do.
    if req.main_worker_id == req.duplicate_worker_id {
        return ApiProblem::new(
            "invalid_merge",
            "main_worker_id and duplicate_worker_id must differ".to_string(),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    // Apply the merge atomically: the survivor's row updates, the
    // duplicate's soft-delete, the audit rows and (under the outbox
    // transport) a `Merged` + `Deleted` outbox row commit in one
    // transaction. The in-memory events follow the commit.
    let ctx = audit_context_of(&caller, client);
    let MergedUnderLock {
        merged,
        duplicate,
        transferred,
    } = match merge_under_lock(&state, &caller, &req, &ctx).await {
        Ok(done) => done,
        Err(refusal) => return refusal,
    };
    state
        .worker_repository
        .merge_committed(merged.id, duplicate.id);

    // Remove duplicate from search index
    if let Err(e) =
        crate::search::delete_off_runtime(&state.search_engine, &duplicate.id.to_string()).await
    {
        crate::metrics::METRICS
            .worker_search_index_failures_total
            .inc();
        tracing::warn!("Failed to remove duplicate from search index: {}", e);
    }

    // Update search index for main
    if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &merged).await {
        crate::metrics::METRICS
            .worker_search_index_failures_total
            .inc();
        tracing::warn!("Failed to update search index for merged worker: {}", e);
    }

    // The response shows what `GET` would show this caller of the survivor.
    // The transferred values are the duplicate's as well, so they are
    // withheld unless both records are open to the caller.
    let shown = read_visibility(&caller, &merged);
    let open = |visibility: Option<&Vec<String>>| {
        visibility.is_some_and(|o| MaskPlan::from_obligations(o).is_empty())
    };
    let transferred_data = (open(shown.as_ref())
        && open(read_visibility(&caller, &duplicate).as_ref()))
    .then_some(serde_json::Value::Object(transferred));

    // Create merge record
    let merge_record = crate::models::MergeRecord {
        id: Uuid::new_v4(),
        main_worker_id: merged.id,
        duplicate_worker_id: duplicate.id,
        status: crate::models::MergeStatus::Completed,
        merged_by: req.merged_by,
        merge_reason: req.merge_reason,
        match_score: None,
        transferred_data,
        merged_at: chrono::Utc::now(),
    };

    let response = crate::models::MergeResponse {
        merge_record,
        main_worker: shown.map(|obligations| {
            crate::privacy::mask_worker_with_obligations(&merged, &obligations, false)
        }),
    };

    ok(StatusCode::OK, response)
}

// ─── Batch Deduplication ────────────────────────────────────────────────────

/// Most records one batch-deduplicate request takes as probes.
const DEDUPLICATE_PAGE_MAX: usize = 1_000;

/// Scans a page of active workers for duplicates.
///
/// Each probe in the page is scored against the workers that follow it and
/// its blocked candidates; for pairs at or above `threshold`
/// records a [`crate::models::ReviewQueueItem`] — `AutoMerged` only when the
/// score clears `auto_merge_threshold` **and** the matcher's evidence is
/// `proven`, otherwise `Pending` (`agents/share/match-evidence.md` §4). A
/// `seen_pairs` set guards against re-recording the same unordered pair.
///
/// The evidence is weighed with value frequencies counted over the workers
/// this scan loaded ([`crate::matching::FrequencySource::from_workers`]),
/// which supplies none below
/// [`crate::matching::MIN_FREQUENCY_POPULATION`].
#[utoipa::path(
    post,
    path = "/api/workers/deduplicate",
    tag = "deduplication",
    request_body = crate::models::BatchDeduplicationRequest,
    responses(
        (status = 200, description = "Deduplication results", body = crate::models::BatchDeduplicationResponse),
        (status = 500, description = "Internal server error")
    )
)]
#[allow(clippy::too_many_lines)] // linear scan + persist + report walk
pub async fn batch_deduplicate(
    State(state): State<AppState>,
    Json(req): Json<crate::models::BatchDeduplicationRequest>,
) -> impl IntoResponse {
    let limit = req.limit.unwrap_or(DEDUPLICATE_PAGE_MAX);
    if limit == 0 || limit > DEDUPLICATE_PAGE_MAX {
        return ApiProblem::new(
            "validation",
            format!("limit must be between 1 and {DEDUPLICATE_PAGE_MAX}"),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    if let Some(after) = req.after {
        match state.worker_repository.row_exists(&after).await {
            Ok(true) => {}
            Ok(false) => {
                return ApiProblem::new("validation", "after names no worker")
                    .respond(StatusCode::UNPROCESSABLE_ENTITY);
            }
            Err(e) => {
                return ApiProblem::new("database_error", format!("Failed to list workers: {e}"))
                    .respond(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    }
    // One more than the scan takes, to tell whether any are left.
    let take = u64::try_from(limit).unwrap_or(u64::MAX);
    let mut workers = match state
        .worker_repository
        .list_active_after(req.after, take + 1)
        .await
    {
        Ok(p) => p,
        Err(e) => {
            return ApiProblem::new("database_error", format!("Failed to list workers: {e}"))
                .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let more = workers.len() > limit;
    workers.truncate(limit);
    let next_after = if more {
        workers.last().map(|record| record.id)
    } else {
        None
    };
    let all_records_scanned = req.after.is_none() && !more;
    let workers_scanned = workers.len();
    let all_pairs_compared =
        all_records_scanned && req.max_candidates.saturating_add(1) >= workers_scanned;
    let frequencies = crate::matching::FrequencySource::from_workers(&workers);
    // Unless every pair is scored anyway, also score each probe against its
    // blocked candidates, wherever they are (as `check-duplicates` does).
    let mut blocked: Vec<Vec<usize>> = vec![Vec::new(); workers_scanned];
    if !all_pairs_compared {
        // Where each record was loaded to.
        let mut at: std::collections::HashMap<Uuid, usize> =
            workers.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        for (i, found) in blocked.iter_mut().enumerate() {
            let ids = match crate::matching::blocking::candidate_ids(
                state.worker_repository.as_ref(),
                &state.search_engine,
                &workers[i],
                50,
            )
            .await
            {
                Ok(ids) => ids,
                Err(e) => {
                    return ApiProblem::new("unavailable", format!("Search unavailable: {e}"))
                        .respond(StatusCode::SERVICE_UNAVAILABLE);
                }
            };
            for id in ids {
                let j = if let Some(j) = at.get(&id) {
                    *j
                } else {
                    match state.worker_repository.get_by_id(&id).await {
                        Ok(Some(record)) => {
                            at.insert(id, workers.len());
                            workers.push(record);
                            workers.len() - 1
                        }
                        // Deleted, or the index lags the table.
                        Ok(None) => continue,
                        Err(e) => {
                            return ApiProblem::new(
                                "database_error",
                                format!("Failed to read worker: {e}"),
                            )
                            .respond(StatusCode::INTERNAL_SERVER_ERROR);
                        }
                    }
                };
                if j != i {
                    found.push(j);
                }
            }
            tokio::task::yield_now().await;
        }
    }
    let mut review_items = Vec::new();
    let mut seen_pairs: std::collections::HashSet<(Uuid, Uuid)> = std::collections::HashSet::new();

    for (i, worker) in workers.iter().take(workers_scanned).enumerate() {
        // Compare each worker only with the ones that FOLLOW it, so every
        // unordered pair {a, b} is considered exactly once.
        // The window of records that follow it in the page, then the blocked
        // candidates that window leaves out.
        let window =
            i + 1..workers_scanned.min(i.saturating_add(req.max_candidates).saturating_add(1));
        let candidates: Vec<_> = window
            .clone()
            .chain(blocked[i].iter().copied().filter(|j| !window.contains(j)))
            .map(|j| workers[j].clone())
            .collect();

        if candidates.is_empty() {
            continue;
        }

        // Score every pair and filter on the request's own threshold.
        // `find_matches` drops anything under the matcher's configured
        // threshold first, so a request for a lower one changed nothing.
        let matches = candidates.iter().filter_map(|c| {
            state
                .matcher
                .match_workers_with_frequencies(worker, c, &frequencies)
                .ok()
        });

        for m in matches {
            // A proven pair is queued whatever its score; it is never merged
            // on that account marked for merging (see `status` below).
            if m.score < req.threshold && !m.evidence.is_proven() {
                continue;
            }

            // Canonicalize the pair (smaller id first) and dedupe via the
            // `seen_pairs` set so the same pair is never queued twice even if
            // it surfaces from both directions of the blocking search.
            let pair = if worker.id < m.worker.id {
                (worker.id, m.worker.id)
            } else {
                (m.worker.id, worker.id)
            };

            if !seen_pairs.insert(pair) {
                continue;
            }

            // The auto-merge gate (`match-evidence.md` §4). A score says how
            // alike the present data is, not that the pair is one worker:
            // identical name and birth date score 1.0 for twins too. So a
            // pair is flagged AutoMerged only when the score clears
            // `auto_merge_threshold` AND the evidence is `proven` (a shared
            // unique identifier, or enough bits). `consistent` and
            // `contradicted` pairs are queued Pending whatever their score.
            // A pair here only because its evidence is proven is below
            // `threshold`, and stays pending whatever `auto_merge_threshold` says.
            let status = if m.score < req.threshold {
                crate::models::ReviewStatus::Pending
            } else {
                crate::models::ReviewStatus::for_scan(
                    m.score,
                    req.auto_merge_threshold,
                    &m.evidence,
                )
            };

            review_items.push(crate::models::ReviewQueueItem {
                id: Uuid::new_v4(),
                worker_id_a: worker.id,
                worker_id_b: m.worker.id,
                match_score: m.score,
                match_quality: m.quality().to_string(),
                detection_method: "batch_deduplication".to_string(),
                score_breakdown: Some(m.breakdown_json()),
                evidence: Some(m.evidence.clone()),
                status,
                reviewed_by: None,
                created_at: chrono::Utc::now(),
                reviewed_at: None,
            });
        }
    }

    // Persist the scan into the stored review queue: normalized-pair
    // upsert refreshes scores on re-scan while a decided row keeps its
    // decision (`status` is never touched on conflict). The response
    // reports the STORED rows, so item ids are stable across scans and
    // prior decisions show through.
    let new_items: Vec<crate::db::review_queue::NewReviewItem> = review_items
        .iter()
        .map(|r| crate::db::review_queue::NewReviewItem {
            record_id_a: r.worker_id_a,
            record_id_b: r.worker_id_b,
            match_score: r.match_score,
            match_quality: r.match_quality.clone(),
            detection_method: r.detection_method.clone(),
            score_breakdown: r.score_breakdown.clone(),
            evidence: r
                .evidence
                .as_ref()
                .and_then(|e| serde_json::to_value(e).ok()),
            status: review_status_token(&r.status).to_string(),
        })
        .collect();
    let rows = match crate::db::review_queue::upsert(&state.db, &new_items).await {
        Ok(rows) => rows,
        Err(e) => {
            return ApiProblem::new(
                "database_error",
                format!("Failed to persist review queue: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let review_items: Vec<crate::models::ReviewQueueItem> =
        rows.iter().map(review_row_to_item).collect();
    let auto_merged = review_items
        .iter()
        .filter(|r| r.status == crate::models::ReviewStatus::AutoMerged)
        .count();
    let queued = review_items
        .iter()
        .filter(|r| r.status == crate::models::ReviewStatus::Pending)
        .count();

    let response = crate::models::BatchDeduplicationResponse {
        workers_scanned,
        all_records_scanned,
        all_pairs_compared,
        next_after,
        duplicates_found: review_items.len(),
        auto_merged,
        queued_for_review: queued,
        review_items,
    };

    ok(StatusCode::OK, response)
}

// ─── Review queue (stored) ──────────────────────────────────────────────────

/// The lowercase wire token for a review status.
fn review_status_token(status: &crate::models::ReviewStatus) -> &'static str {
    match status {
        crate::models::ReviewStatus::Pending => "pending",
        crate::models::ReviewStatus::Confirmed => "confirmed",
        crate::models::ReviewStatus::Rejected => "rejected",
        crate::models::ReviewStatus::AutoMerged => "automerged",
    }
}

/// Parse a stored status token (unknown tokens read as `pending`).
fn parse_review_status(token: &str) -> crate::models::ReviewStatus {
    match token {
        "confirmed" => crate::models::ReviewStatus::Confirmed,
        "rejected" => crate::models::ReviewStatus::Rejected,
        "automerged" => crate::models::ReviewStatus::AutoMerged,
        _ => crate::models::ReviewStatus::Pending,
    }
}

/// Map a stored review-queue row onto the wire item shape.
fn review_row_to_item(
    row: &crate::db::review_queue::ReviewQueueRow,
) -> crate::models::ReviewQueueItem {
    crate::models::ReviewQueueItem {
        id: row.id,
        worker_id_a: row.record_id_a,
        worker_id_b: row.record_id_b,
        match_score: row.match_score,
        match_quality: row.match_quality.clone(),
        detection_method: row.detection_method.clone(),
        score_breakdown: row.score_breakdown.clone(),
        // A row from before the column, or one that no longer parses,
        // reads as no evidence rather than failing the list.
        evidence: row
            .evidence
            .clone()
            .and_then(|e| serde_json::from_value(e).ok()),
        status: parse_review_status(&row.status),
        reviewed_by: row.reviewed_by.clone(),
        created_at: crate::db::convert::offset_to_ts(row.created_at),
        reviewed_at: row.reviewed_at.map(crate::db::convert::offset_to_ts),
    }
}

/// Query parameters for the review-queue list endpoint. The page,
/// `limit` and `cursor`, is read from the URI by [`CursorPage::new`].
#[derive(Debug, serde::Deserialize, utoipa::IntoParams)]
pub struct ReviewQueueListQuery {
    /// Optional status-token filter (`pending` / `confirmed` /
    /// `rejected` / `automerged`).
    pub status: Option<String>,
    /// Maximum items per page (default 100, max 500; anything else is `422`).
    /// Read from the URI by [`CursorPage::new`], declared here for `OpenAPI`.
    #[param(value_type = Option<u64>)]
    #[serde(default)]
    pub limit: Option<String>,
    /// Signed cursor from a previous page's `Link: rel="next"` header.
    /// Read from the URI by [`CursorPage::new`].
    #[serde(default)]
    pub cursor: Option<String>,
}

/// List the stored deduplication review queue (newest first), one signed
/// cursor page at a time with a `Link: rel="next"` header while more rows
/// follow.
#[utoipa::path(
    get,
    path = "/api/workers/review-queue",
    tag = "deduplication",
    params(ReviewQueueListQuery),
    responses(
        (status = 200, description = "Stored review-queue items", body = crate::models::ReviewQueueListResponse),
        (status = 422, description = "Unknown status token, invalid limit, or bad cursor"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_review_queue(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<ReviewQueueListQuery>,
) -> axum::response::Response {
    if let Some(status) = query.status.as_deref()
        && !matches!(status, "pending" | "confirmed" | "rejected" | "automerged")
    {
        return ApiProblem::new(
            "invalid_status",
            format!("unknown review status `{status}`"),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY)
        .into_response();
    }
    let page = match page_of(&uri, limits(REVIEW_QUEUE_DEFAULT_LIMIT, MAX_LIMIT)) {
        Ok(page) => page,
        Err(refused) => return invalid_page(&refused),
    };
    match crate::db::review_queue::list(
        &state.db,
        query.status.as_deref(),
        page.offset(),
        page.limit().saturating_add(1),
    )
    .await
    {
        Ok(rows) => {
            let (rows, more_follow) = page.split(rows);
            let items: Vec<crate::models::ReviewQueueItem> =
                rows.iter().map(review_row_to_item).collect();
            let total = items.len();
            with_next(
                &page,
                more_follow,
                ok(
                    StatusCode::OK,
                    crate::models::ReviewQueueListResponse { items, total },
                )
                .into_response(),
            )
        }
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to list review queue: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR)
        .into_response(),
    }
}

/// Decide one `pending` review item (`confirmed` or `rejected`).
///
/// The transition guard is first-writer-wins in SQL: only a `pending`
/// item can be decided; an already-decided item returns `422`, an
/// unknown id `404`.
#[utoipa::path(
    post,
    path = "/api/workers/review-queue/{id}/decision",
    tag = "deduplication",
    request_body = crate::models::ReviewDecisionRequest,
    responses(
        (status = 200, description = "The decided item", body = crate::models::ReviewQueueItem),
        (status = 404, description = "No review item with that id"),
        (status = 422, description = "Item already decided"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn review_decision(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<crate::models::ReviewDecisionRequest>,
) -> axum::response::Response {
    let token = match req.status {
        crate::models::ReviewDecision::Confirmed => "confirmed",
        crate::models::ReviewDecision::Rejected => "rejected",
    };
    let reviewed_by = caller.claims().map(|c| c.sub.clone());
    match crate::db::review_queue::decide(&state.db, id, token, reviewed_by.as_deref()).await {
        Ok(crate::db::review_queue::DecideOutcome::Decided(row)) => {
            ok(StatusCode::OK, review_row_to_item(&row)).into_response()
        }
        Ok(crate::db::review_queue::DecideOutcome::NotFound) => {
            ApiProblem::new("not_found", format!("no review item {id}"))
                .respond(StatusCode::NOT_FOUND)
                .into_response()
        }
        Ok(crate::db::review_queue::DecideOutcome::AlreadyDecided(current)) => ApiProblem::new(
            "invalid_review_transition",
            format!("item is `{current}`; only `pending` items can be decided"),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY)
        .into_response(),
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to decide review item: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR)
        .into_response(),
    }
}

// ─── Data Export (GDPR Right of Access) ─────────────────────────────────────

/// Exports all stored data for a worker as JSON (GDPR right of access).
/// `200` with the export document, `404` if not found.
#[utoipa::path(
    get,
    path = "/api/workers/{id}/export",
    tag = "privacy",
    params(
        ("id" = Uuid, Path, description = "Worker UUID")
    ),
    responses(
        (status = 200, description = "Worker data export"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 404, description = "Worker not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn export_worker_data(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    match state.worker_repository.get_by_id(&id).await {
        Ok(Some(worker)) => {
            // The same record-level decision and mask as `GET /{id}`,
            // before the access is recorded.
            let obligations =
                match authorize_record(&caller, Action::Read, &worker_resource_attrs(&worker)) {
                    Ok(obligations) => obligations,
                    Err((status, reason)) => {
                        return ApiProblem::new("forbidden", reason).respond(status);
                    }
                };
            // An Art. 15 export hands over the whole record — the single
            // most consequential read this service serves, so it is
            // audited whatever the caller declared.
            if disclosure::record_access(
                &state.audit_log,
                "Worker",
                id,
                disclosure::action::EXPORT,
                caller.claims().map(|c| c.sub.as_str()),
                &access,
            )
            .await
            .is_err()
            {
                return audit_unavailable();
            }
            let shown = crate::privacy::mask_worker_with_obligations(&worker, &obligations, false);
            let export = crate::privacy::export_worker_data(&shown);
            ok(StatusCode::OK, export)
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Worker with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve worker: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Returns a worker with sensitive fields (tax id, document numbers, phone,
/// email, address) masked for least-privilege display. `404` if not found.
#[utoipa::path(
    get,
    path = "/api/workers/{id}/masked",
    tag = "privacy",
    params(
        ("id" = Uuid, Path, description = "Worker UUID")
    ),
    responses(
        (status = 200, description = "Masked worker data"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 404, description = "Worker not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_worker_masked(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    match state.worker_repository.get_by_id(&id).await {
        Ok(Some(worker)) => {
            let obligations =
                match authorize_record(&caller, Action::Read, &worker_resource_attrs(&worker)) {
                    Ok(obligations) => obligations,
                    Err((status, reason)) => {
                        return ApiProblem::new("forbidden", reason).respond(status);
                    }
                };
            // A masked read is still a disclosure: the caller learns the
            // record exists and reads most of it. Recorded as `read`, the
            // same action the person service uses for its masked view —
            // the accounting does not currently distinguish masked from
            // full, and inventing a worker-only action would only put the
            // two services out of step.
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
            // The full mask, plus any field group an obligation names.
            let masked = crate::privacy::mask_worker_with_obligations(&worker, &obligations, true);
            ok(StatusCode::OK, masked)
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Worker with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve worker: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

// ─── Audit Log Endpoints ────────────────────────────────────────────────────

/// Query parameters shared by the per-worker and recent audit endpoints.
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct AuditLogQuery {
    /// Maximum number of results (default: 50, max: 500)
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
}

/// Serde default for the audit-query `limit` fields when the client omits it.
fn default_audit_limit() -> i64 {
    50
}

/// The record-level decision on the **stored** worker `id`, soft-deleted
/// and erased rows included, for the handlers that outlive the record: its
/// audit trail and its erasure. `get_by_id` hides those rows.
///
/// Where no row is stored there are no attributes to decide on, so the
/// caller must hold the destructive permission whatever `action` was asked
/// for. Loads nothing and allows when `WORKER_REQUIRE_AUTH` is off.
async fn authorize_stored(
    state: &AppState,
    caller: &MaybeAuthUser,
    action: Action,
    id: Uuid,
) -> Result<Vec<String>, Response> {
    if !require_auth() {
        return Ok(Vec::new());
    }
    let decision = match crate::db::repositories::read_for_verification(&state.db, id).await {
        Ok(Some(worker)) => authorize_record(caller, action, &worker_resource_attrs(&worker)),
        Ok(None) => authorize_record(caller, Action::Destructive, &BTreeMap::new()),
        Err(e) => {
            return Err(ApiProblem::new(
                "database_error",
                format!("Failed to retrieve worker: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR));
        }
    };
    decision.map_err(|(status, reason)| ApiProblem::new("forbidden", reason).respond(status))
}

/// The decision for an audit list that spans records. There is no one
/// record to decide on and the rows carry value snapshots, so it takes the
/// destructive permission, as the bulk links pull does. Allows when
/// `WORKER_REQUIRE_AUTH` is off.
fn authorize_audit_list(caller: &MaybeAuthUser) -> Result<(), Response> {
    authorize_record(caller, Action::Destructive, &BTreeMap::new())
        .map(|_| ())
        .map_err(|(status, reason)| ApiProblem::new("forbidden", reason).respond(status))
}

/// Returns the audit trail for one worker, newest first (limit capped at 500).
///
/// Takes the same record-level decision as reading the record, on the
/// stored row, so the trail of a soft-deleted worker is still readable by a
/// caller the policy allows. Any `mask` obligation withholds the
/// `old_values` / `new_values` snapshots, which hold the record unmasked.
#[utoipa::path(
    get,
    path = "/api/workers/{id}/audit",
    tag = "audit",
    params(
        ("id" = Uuid, Path, description = "Worker UUID"),
        AuditLogQuery
    ),
    responses(
        (status = 200, description = "Audit logs retrieved successfully"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 500, description = "Database error")
    )
)]
pub async fn get_worker_audit_logs(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(params): Query<AuditLogQuery>,
    caller: MaybeAuthUser,
) -> impl IntoResponse {
    // Cap the page at 500 so an audit query cannot pull an unbounded history.
    let limit = params.limit.min(500);

    let obligations = match authorize_stored(&state, &caller, Action::Read, id).await {
        Ok(obligations) => obligations,
        Err(refusal) => return refusal,
    };
    let withhold = !MaskPlan::from_obligations(&obligations).is_empty();

    // `"Worker"` is the audit entity-type discriminator; logs are returned
    // newest-first by the repository.
    match state
        .audit_log
        .get_logs_for_entity("Worker", id, u64::try_from(limit).unwrap_or(0))
        .await
    {
        Ok(mut logs) => {
            if withhold {
                for row in &mut logs {
                    row.old_values = None;
                    row.new_values = None;
                }
            }
            ok(StatusCode::OK, logs)
        }
        Err(e) => {
            let error = ApiProblem::new(
                "database_error",
                format!("Failed to retrieve audit logs: {e}"),
            );
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Returns the most recent audit entries system-wide (limit capped at 500).
#[utoipa::path(
    get,
    path = "/api/audit/recent",
    tag = "audit",
    params(AuditLogQuery),
    responses(
        (status = 200, description = "Recent audit logs retrieved successfully"),
        (status = 403, description = "Policy denied the system-wide audit trail"),
        (status = 500, description = "Database error")
    )
)]
pub async fn get_recent_audit_logs(
    State(state): State<AppState>,
    Query(params): Query<AuditLogQuery>,
    caller: MaybeAuthUser,
) -> impl IntoResponse {
    if let Err(refusal) = authorize_audit_list(&caller) {
        return refusal;
    }
    let limit = params.limit.min(500);

    match state
        .audit_log
        .get_recent_logs(u64::try_from(limit).unwrap_or(0))
        .await
    {
        Ok(logs) => ok(StatusCode::OK, logs),
        Err(e) => {
            let error = ApiProblem::new(
                "database_error",
                format!("Failed to retrieve audit logs: {e}"),
            );
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Erase a worker under GDPR Art. 17.
///
/// `POST /api/workers/{id}/erase` — destroys the worker's child rows
/// (names, identifiers, addresses, contacts, documents, emergency
/// contacts, photos, links, match scores), scrubs the parent row's own
/// personal fields, retires the record, withdraws its cross-service
/// links, destroys the content of every audit row about it, and appends a
/// chained `erased` accountability row. The audit hash chain keeps
/// verifying, because redaction preserves each row's stored hash and
/// linkage (see [`crate::compliance::erasure`]).
///
/// This is **not** the soft delete. `DELETE /{id}` retires a record and
/// keeps its data; this destroys the data and is irreversible — which is
/// why it is a **destructive** action under ABAC
/// ([`super::auth::DESTRUCTIVE_POST_SUFFIXES`]) and requires
/// `access=admin`. It also takes the record-level decision
/// `DELETE /{id}` takes.
///
/// Runs in a transaction. The child deletes, the parent scrub, and the
/// tombstone-name insert are separate statements, and a failure between
/// them would leave a record with no names and un-scrubbed demographics —
/// worse than either outcome on its own.
///
/// Idempotent, and answers for an unknown id rather than `404`: a
/// subject's right to erasure does not lapse once the record is
/// soft-deleted (the audit content held about it is still personal data),
/// and a `404` would confirm to a prober which ids are unknown.
#[utoipa::path(
    post,
    path = "/api/workers/{id}/erase",
    tag = "privacy",
    params(("id" = Uuid, Path, description = "Worker UUID")),
    responses(
        (status = 200, description = "Erasure outcome"),
        (status = 403, description = "Policy denied this destructive action"),
        (status = 500, description = "Database error")
    )
)]
pub async fn erase_worker(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    // The decision `DELETE /{id}` takes, on the stored row, so a
    // soft-deleted record can still be erased.
    if let Err(refusal) = authorize_stored(&state, &caller, Action::Delete, id).await {
        return refusal;
    }
    let actor = caller.claims().map(|c| c.sub.as_str());
    let mut txn = match state.db.begin().await {
        Ok(txn) => txn,
        Err(e) => {
            return ApiProblem::new(
                "database_error",
                format!("Failed to start the erasure transaction: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let outcome =
        match crate::compliance::erasure::erase(&mut txn, id, actor, &access, &state.audit_log)
            .await
        {
            Ok(outcome) => outcome,
            Err(e) => {
                return ApiProblem::new("database_error", format!("Failed to erase: {e}"))
                    .respond(StatusCode::INTERNAL_SERVER_ERROR);
            }
        };
    if let Err(e) = txn.commit().await {
        return ApiProblem::new(
            "database_error",
            format!("Failed to commit the erasure: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR);
    }

    outcome.announce(id, state.event_publisher.as_ref());

    // The search index holds a copy of the personal data, so an erasure
    // that leaves it indexed has not erased anything a search can reach.
    // A failure here is logged rather than fatal: the durable data is
    // already gone and the transaction has committed, so refusing the
    // response would misreport a completed erasure as a failure.
    if let Err(e) = crate::search::delete_off_runtime(&state.search_engine, &id.to_string()).await {
        crate::metrics::METRICS
            .worker_search_index_failures_total
            .inc();
        tracing::error!(%e, worker_id = %id, "erased the record but failed to drop it from the search index");
    }

    let value = serde_json::to_value(&outcome).unwrap_or_else(|_| serde_json::json!({}));
    ok(StatusCode::OK, value)
}

/// Accounting of disclosures for one worker (HIPAA §164.528).
///
/// `GET /api/workers/{id}/audit/disclosures` — every audit row for this
/// worker classified as an outward **disclosure** rather than an internal
/// access, newest first.
///
/// Gated by the same record-level authorization as reading the record:
/// learning who a record was disclosed to reveals that the record
/// exists, so the accounting cannot be more open than the record it
/// describes. Like the per-worker audit trail, it answers for a
/// soft-deleted or erased worker, decides an id with no stored row as a
/// destructive action, and withholds `old_values` / `new_values` under any
/// `mask` obligation.
///
/// The response states whether read-auditing is switched on. Without
/// that caveat the endpoint is actively misleading: with
/// `WORKER_AUDIT_READS` off an empty list means "reads are not being
/// recorded", not "this record was never disclosed", and §164.528 is a
/// question a patient is entitled to a truthful answer to.
#[utoipa::path(
    get,
    path = "/api/workers/{id}/audit/disclosures",
    tag = "audit",
    params(
        ("id" = Uuid, Path, description = "Worker UUID"),
        AuditLogQuery
    ),
    responses(
        (status = 200, description = "Accounting of disclosures"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 500, description = "Database error")
    )
)]
pub async fn get_worker_disclosures(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(params): Query<AuditLogQuery>,
    caller: MaybeAuthUser,
) -> impl IntoResponse {
    let limit = params.limit.min(500);

    // Concealment first: an unauthorised caller must not learn the record
    // exists by asking for its disclosure history. The decision is on the
    // stored row, so the accounting outlives a soft delete (UPD-6).
    let obligations = match authorize_stored(&state, &caller, Action::Read, id).await {
        Ok(obligations) => obligations,
        Err(refusal) => return refusal,
    };
    let withhold = !MaskPlan::from_obligations(&obligations).is_empty();

    match state
        .audit_log
        .disclosures_for_entity(id, u64::try_from(limit).unwrap_or(0))
        .await
    {
        Ok(mut rows) => {
            if withhold {
                for row in &mut rows {
                    row.old_values = None;
                    row.new_values = None;
                }
            }
            let auditing = crate::compliance::audit_reads();
            ok(
                StatusCode::OK,
                serde_json::json!({
                    "id": id,
                    "read_auditing_enabled": auditing,
                    "count": rows.len(),
                    "caveat": if auditing {
                        "complete for the period read-auditing has been enabled"
                    } else {
                        "INCOMPLETE — WORKER_AUDIT_READS is off, so read disclosures are not \
                         being recorded; only disclosure-flagged mutations appear here"
                    },
                    "disclosures": rows,
                }),
            )
        }
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to retrieve the accounting of disclosures: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// Verify row-level record integrity across a page of worker records.
///
/// `GET /api/records/verify?limit=100` — recomputes each record's content
/// hash and reports every mismatch (HIPAA §164.312(c)).
///
/// This is the **complement** to `/api/audit/verify`, not a duplicate of
/// it. The audit chain proves the *trail* was not rewritten; this proves
/// the *records* were not edited out of band. An attacker with SQL access
/// who edits a stored name or identifier and writes no audit row defeats
/// the first control and is caught by this one.
///
/// Rows written before the `content_hash` column existed report as
/// `unhashed` rather than as mismatches: adopting the control on a
/// populated table must not produce a wall of false positives, and they
/// are hashed on their next write. They are *not* back-filled, because
/// computing a hash from the current content would certify whatever is
/// there — which is the claim the hash exists to test.
#[utoipa::path(
    get,
    path = "/api/records/verify",
    tag = "audit",
    params(AuditLogQuery),
    responses(
        (status = 200, description = "Record integrity report"),
        (status = 500, description = "Database error")
    )
)]
pub async fn verify_record_integrity(
    State(state): State<AppState>,
    Query(params): Query<AuditLogQuery>,
) -> impl IntoResponse {
    // Verification is O(rows) with a SHA-256 and a record assembly each,
    // so an unbounded limit is a CPU denial-of-service (SEC-M1).
    let limit = params.limit.clamp(1, 500);

    let rows = match crate::db::repositories::rows_for_verification(&state.db, limit).await {
        Ok(rows) => rows,
        Err(e) => {
            return ApiProblem::new(
                "database_error",
                format!("Failed to read records for verification: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

    // Assemble each record so the digest covers the child tables too —
    // which is the whole point, since a name or identifier edit lives
    // there. One query per record, which is why the limit is capped.
    let mut records = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.id;
        let stored = (
            row.content_hash,
            row.content_hash_sha3,
            row.content_mac,
            row.deleted_at.map(|d| d.timestamp_micros()),
        );
        match crate::db::repositories::read_for_verification(&state.db, id).await {
            Ok(Some(worker)) => {
                records.push(crate::compliance::record_integrity::StoredRecord {
                    worker,
                    sha256: stored.0,
                    sha3: stored.1,
                    mac: stored.2,
                    deleted_at_micros: stored.3,
                });
            }
            // A row that vanished between the two queries is not a
            // mismatch; skipping it is honest, and the count reflects it.
            Ok(None) => {}
            Err(e) => {
                return ApiProblem::new(
                    "database_error",
                    format!("Failed to assemble record {id} for verification: {e}"),
                )
                .respond(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    }

    let mut report = crate::compliance::record_integrity::verify(&records);

    // Assessments carry their own digest (see `assessment_hash`), so they
    // are verified alongside and folded into the same report — a caller
    // asking "is this service's data intact?" should not have to know the
    // answer lives in two places.
    match crate::db::assessments::rows_for_verification(&state.db, limit).await {
        Ok(rows) => {
            let assessments = crate::compliance::record_integrity::verify_assessments(&rows);
            report.records += assessments.records;
            report.intact += assessments.intact;
            report.unhashed += assessments.unhashed;
            report.mismatched.extend(assessments.mismatched);
            report.verified = report.mismatched.is_empty();
        }
        Err(e) => {
            return ApiProblem::new(
                "database_error",
                format!("Failed to read assessments for verification: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
    let interpretation = if report.verified {
        "no record in the verified window differs from its stored hash; covers workers and \
         their assessments, and attests to the records rather than to the audit trail — \
         see /api/audit/verify for that"
    } else {
        "a mismatch means the record's content changed without the service rehashing it — \
         either an out-of-band SQL edit, or a write path that forgot to rehash; investigate \
         the named ids against the audit trail"
    };
    ok(
        StatusCode::OK,
        serde_json::json!({
            "limit": limit,
            "verified": report.verified,
            "records": report.records,
            "intact": report.intact,
            "unhashed": report.unhashed,
            "mismatched": report.mismatched,
            "interpretation": interpretation,
        }),
    )
}

/// Take a chain checkpoint — the external witness against wholesale
/// deletion.
///
/// `GET /api/audit/checkpoint` returns a signed statement of the chain's
/// current head, position and depth. **Store it outside this service's
/// database.** A checkpoint kept alongside the data it witnesses is
/// worthless: whoever can delete audit rows can delete the checkpoint in
/// the same transaction, and its MAC prevents forgery, not deletion.
///
/// It is also emitted as an `INFO` log line on the `audit_checkpoint`
/// target, so a deployment that already ships logs off the host has a
/// witness without building anything further.
///
/// `204` when the chain is empty: there is nothing to witness, and a
/// checkpoint any future state satisfies would be worse than none.
#[utoipa::path(
    get,
    path = "/api/audit/checkpoint",
    tag = "audit",
    responses(
        (status = 200, description = "A signed chain checkpoint"),
        (status = 204, description = "The chain is empty"),
        (status = 500, description = "Database error")
    )
)]
pub async fn take_audit_checkpoint(State(state): State<AppState>) -> impl IntoResponse {
    let now = chrono::Utc::now().timestamp_micros();
    match crate::compliance::checkpoint::Checkpoint::take(&state.db, now).await {
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Ok(Some(checkpoint)) => {
            tracing::info!(
                target: "audit_checkpoint",
                version = %checkpoint.version,
                anchor_id = checkpoint.anchor_id,
                head = %checkpoint.head,
                rows_at_or_before = checkpoint.rows_at_or_before,
                taken_at_micros = checkpoint.taken_at_micros,
                mac = checkpoint.mac.as_deref().unwrap_or("none"),
                "audit chain checkpoint"
            );
            let value = serde_json::to_value(&checkpoint).unwrap_or(serde_json::Value::Null);
            ok(StatusCode::OK, value)
        }
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to take a checkpoint: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// Check whether the chain still honours a recorded checkpoint.
///
/// `POST /api/audit/checkpoint/verify`. This is the half that detects
/// deletion: the chain cannot see rows removed from its tail, because
/// nothing is left to break.
#[utoipa::path(
    post,
    path = "/api/audit/checkpoint/verify",
    tag = "audit",
    responses(
        (status = 200, description = "Whether the chain honours the checkpoint"),
        (status = 500, description = "Database error")
    )
)]
pub async fn verify_audit_checkpoint(
    State(state): State<AppState>,
    Json(checkpoint): Json<crate::compliance::checkpoint::Checkpoint>,
) -> impl IntoResponse {
    match checkpoint.verify_against(&state.db).await {
        Ok(verdict) => {
            let honoured = verdict == crate::compliance::checkpoint::CheckpointVerdict::Honoured;
            if !honoured {
                tracing::error!(
                    target: "audit_checkpoint",
                    anchor_id = checkpoint.anchor_id,
                    ?verdict,
                    "audit chain does not honour a recorded checkpoint"
                );
            }
            ok(
                StatusCode::OK,
                serde_json::json!({
                    "honoured": honoured,
                    "verdict": verdict,
                }),
            )
        }
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to verify the checkpoint: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// Verify the tamper-evident audit hash chain.
///
/// `GET /api/audit/verify?limit=1000` — recomputes the trailing rows and
/// reports every linkage or content break (HIPAA §164.312(c)).
///
/// Attests to the **audit trail** only, not to the `workers` rows; the
/// response says so, because the difference matters to whoever reads it.
#[utoipa::path(
    get,
    path = "/api/audit/verify",
    tag = "audit",
    params(AuditLogQuery),
    responses(
        (status = 200, description = "Chain verification report"),
        (status = 500, description = "Database error")
    )
)]
pub async fn verify_audit_chain(
    State(state): State<AppState>,
    Query(params): Query<AuditLogQuery>,
) -> impl IntoResponse {
    // Verification is O(rows) with a SHA-256 each, so an unbounded limit
    // is a CPU denial-of-service (the SEC-M1 bound-every-input rule).
    let limit = u64::try_from(params.limit).unwrap_or(1000).clamp(1, 10_000);
    match state.audit_log.verify_chain(limit).await {
        Ok(report) => {
            let interpretation = if report.verified {
                "no break detected in the verified window; this attests to the audit trail \
                 only, not to the worker records"
            } else {
                "a break means rows were inserted, deleted, reordered, or edited since they \
                 were written — investigate the named seq/id; a concurrent audit write on a \
                 pooled connection can also fork the chain, which reports as a linkage break"
            };
            ok(
                StatusCode::OK,
                serde_json::json!({
                    "limit": limit,
                    "verified": report.verified,
                    "rows": report.rows,
                    "intact": report.intact,
                    "redacted": report.redacted,
                    "unchained": report.unchained,
                    "head": report.head,
                    "breaks": report.breaks,
                    "interpretation": interpretation,
                }),
            )
        }
        Err(e) => {
            let error = ApiProblem::new(
                "database_error",
                format!("Failed to verify the audit chain: {e}"),
            );
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// A refused read-audit write, as a `503 Service Unavailable` response.
///
/// `503` rather than `500`: nothing is wrong with the request, and nothing
/// was disclosed — the service is temporarily unable to account for a read
/// of personal data, so it declines to serve one, and the status is
/// retryable. Only reachable when `WORKER_AUDIT_FAIL_CLOSED` is on.
fn audit_unavailable() -> Response {
    ApiProblem::new(
        "audit_unavailable",
        "the access could not be recorded in the audit trail, so the read was refused",
    )
    .respond(StatusCode::SERVICE_UNAVAILABLE)
}

/// Query parameters for the by-user audit endpoint.
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct UserAuditLogQuery {
    /// User ID to filter by
    pub user_id: String,

    /// Maximum number of results (default: 50, max: 500)
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
}

/// Returns audit entries performed by a given user (limit capped at 500).
#[utoipa::path(
    get,
    path = "/api/audit/user",
    tag = "audit",
    params(UserAuditLogQuery),
    responses(
        (status = 200, description = "User audit logs retrieved successfully"),
        (status = 403, description = "Policy denied the system-wide audit trail"),
        (status = 500, description = "Database error")
    )
)]
pub async fn get_user_audit_logs(
    State(state): State<AppState>,
    Query(params): Query<UserAuditLogQuery>,
    caller: MaybeAuthUser,
) -> impl IntoResponse {
    if let Err(refusal) = authorize_audit_list(&caller) {
        return refusal;
    }
    let limit = params.limit.min(500);

    match state
        .audit_log
        .get_logs_by_user(&params.user_id, u64::try_from(limit).unwrap_or(0))
        .await
    {
        Ok(logs) => ok(StatusCode::OK, logs),
        Err(e) => {
            let error = ApiProblem::new(
                "database_error",
                format!("Failed to retrieve audit logs: {e}"),
            );
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// The service-identification document served at `GET /api/compliance`.
///
/// Software identification and build provenance — the runtime surface an
/// assessment reads instead of reconstructing the deployment's
/// configuration by hand.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ComplianceIdentification {
    /// Service name.
    pub service: &'static str,
    /// Build provenance.
    pub build: crate::compliance::Build,
    /// Whether the artefact carries reproducible-release evidence.
    pub reproducible_release: bool,
    /// The declared data-protection posture: residency (GDPR Ch. V), lawful
    /// basis (Art. 6) and special-category condition (Art. 9), each
    /// `undeclared` until the deployment sets it.
    pub data_protection: crate::compliance::DataProtection,
    /// Column-level AEAD encryption posture for special-category assessment
    /// fields (`NW-5`).
    pub data_encryption: crate::compliance::data_encryption::EncryptionPosture,
    /// Controller-configured automated record and audit retention windows (`NW-13`).
    pub retention: crate::compliance::retention::RetentionPosture,
    /// What this service does **not** claim, stated so an assessment does
    /// not have to infer it from silence.
    pub not_claimed: Vec<&'static str>,
}

impl ComplianceIdentification {
    /// Read the current identification.
    #[must_use]
    pub fn current() -> Self {
        let build = crate::compliance::Build::current();
        Self {
            service: env!("CARGO_PKG_NAME"),
            build,
            reproducible_release: build.is_reproducible_release(),
            data_protection: crate::compliance::DataProtection::get().clone(),
            data_encryption: crate::compliance::data_encryption::posture(),
            retention: crate::compliance::retention::posture(),
            not_claimed: vec![
                "Enforcement of a cross-border block: the residency declaration \
                 records an export leaving the region as a transfer, it does not \
                 refuse it.",
                "IEC 62304 safety classification: serving a FHIR Practitioner \
                 representation does not make this a medical device. No output drives \
                 an individual's treatment (compliance-for-healthcare.md §2.4).",
                "Certified health-IT module: the family serves FHIR R5 against an ONC \
                 certification targeting R4 + US Core.",
            ],
        }
    }
}

/// Service identification and build provenance.
///
/// `GET /api/compliance`
pub async fn compliance_identification() -> impl IntoResponse {
    (StatusCode::OK, Json(ComplianceIdentification::current()))
}

/// The `CycloneDX` SBOM and SOUP register.
///
/// `GET /api/compliance/sbom` — derived from the crate's own `Cargo.lock`
/// at compile time, so it cannot drift from the running binary.
///
/// Deliberately **not** on the guard's public allow-list: it names the
/// exact version of every dependency in the running binary, which is what
/// an attacker needs to match this deployment against published
/// advisories, so it needs a verified caller even with
/// `WORKER_REQUIRE_AUTH` off, when the guard lets everyone through.
pub async fn compliance_sbom(_caller: AuthUser) -> impl IntoResponse {
    (StatusCode::OK, Json(crate::compliance::soup::sbom()))
}

#[cfg(test)]
mod compliance_tests {
    use super::ComplianceIdentification;

    /// The identification names the service and carries build provenance.
    #[test]
    fn identification_carries_provenance() {
        let id = ComplianceIdentification::current();
        assert_eq!(id.service, "worker-service");
        assert!(!id.build.version.is_empty());
    }

    /// What is *not* claimed is stated explicitly. An assessment reading
    /// this endpoint should not have to infer the absence of a
    /// medical-device classification from its absence in the JSON —
    /// especially here, where the crate serves FHIR `Practitioner` and
    /// the inference could easily run the other way.
    #[test]
    fn states_what_is_not_claimed() {
        let id = ComplianceIdentification::current();
        assert!(
            id.not_claimed.iter().any(|c| c.contains("IEC 62304")),
            "the absent safety classification must be stated, not merely omitted"
        );
        assert!(id.not_claimed.iter().any(|c| c.contains("R4 + US Core")));
    }
}

#[cfg(test)]
mod sec_g3_tests {
    use super::{ResultDisposition, Uuid, Worker, readable_candidates, search_result_disposition};
    use crate::models::{Gender, HumanName};

    fn worker(family: &str) -> Worker {
        Worker::new(
            HumanName {
                use_type: None,
                family: family.to_string(),
                given: vec!["Avery".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        )
    }

    /// Denied ⇒ omitted whatever the client asked; a `mask` obligation
    /// masks even when the client did not ask; with no obligation, mask
    /// iff the client asked (the behaviour with enforcement off).
    #[test]
    fn search_result_disposition_conceals_masks_and_keeps_client_param() {
        let mask = ["mask".to_string()];
        let field_mask = ["mask:identifiers".to_string()];
        assert_eq!(
            search_result_disposition(None, false),
            ResultDisposition::Omit
        );
        assert_eq!(
            search_result_disposition(None, true),
            ResultDisposition::Omit
        );
        assert_eq!(
            search_result_disposition(Some(&[]), false),
            ResultDisposition::Full
        );
        assert_eq!(
            search_result_disposition(Some(&[]), true),
            ResultDisposition::Masked
        );
        assert_eq!(
            search_result_disposition(Some(&mask), false),
            ResultDisposition::Masked
        );
        assert_eq!(
            search_result_disposition(Some(&field_mask), false),
            ResultDisposition::Masked
        );
    }

    #[test]
    fn readable_candidates_drops_denied_and_marks_masked() {
        let (denied, masked, field_masked, full) = (
            worker("Denied"),
            worker("Masked"),
            worker("FieldMasked"),
            worker("Full"),
        );
        let (denied_id, masked_id, field_masked_id, full_id) =
            (denied.id, masked.id, field_masked.id, full.id);
        let (kept, masked_plans) =
            readable_candidates(vec![denied, masked, field_masked, full], |w| {
                match w.name.family.as_str() {
                    "Denied" => None,
                    "Masked" => Some(vec!["mask".to_string()]),
                    "FieldMasked" => Some(vec!["mask:identifiers".to_string()]),
                    _ => Some(vec![]),
                }
            });
        let kept_ids: Vec<Uuid> = kept.iter().map(|w| w.id).collect();
        assert_eq!(kept_ids, vec![masked_id, field_masked_id, full_id]);
        assert!(!kept_ids.contains(&denied_id));
        assert!(masked_plans.get(&masked_id).is_some_and(|p| p.mask_all));
        assert!(
            masked_plans
                .get(&field_masked_id)
                .is_some_and(|p| !p.mask_all && p.masks_group("identifiers"))
        );
        assert!(!masked_plans.contains_key(&full_id));

        let (kept, masked_plans) =
            readable_candidates(vec![worker("A"), worker("B")], |_| Some(vec![]));
        assert_eq!(kept.len(), 2);
        assert!(masked_plans.is_empty());
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::transfer_worker_data;
    use crate::models::{
        ContactPoint, ContactPointSystem, DocumentType, EmergencyContact, Gender, HumanName,
        Identifier, IdentifierType, IdentityDocument, NameUse, Worker,
    };

    fn name(family: &str) -> HumanName {
        HumanName {
            use_type: None,
            family: family.into(),
            given: vec!["A".into()],
            prefix: vec![],
            suffix: vec![],
        }
    }

    fn doc(number: &str) -> IdentityDocument {
        IdentityDocument {
            document_type: DocumentType::Passport,
            number: number.into(),
            issuing_country: None,
            issuing_authority: None,
            issue_date: None,
            expiry_date: None,
            verified: false,
        }
    }

    fn contact(name: &str) -> EmergencyContact {
        EmergencyContact {
            name: name.into(),
            relationship: "sibling".into(),
            telecom: vec![],
            address: None,
            is_primary: false,
        }
    }

    fn phone(v: &str) -> ContactPoint {
        ContactPoint {
            system: ContactPointSystem::Phone,
            value: v.into(),
            use_type: None,
        }
    }

    /// A merge carries across what the survivor lacks and skips what it
    /// already holds, records the identifiers and tax id it moved, keeps the
    /// duplicate's name as an old alias, and links the survivor to it.
    #[test]
    fn transfer_moves_only_what_the_survivor_lacks() {
        let shared_id = Identifier::new(IdentifierType::SSN, "urn:ssn".into(), "111".into());
        let mut main = Worker::new(name("Main"), Gender::Female);
        main.identifiers = vec![shared_id.clone()];
        main.telecom = vec![phone("0100")];
        main.documents = vec![doc("P1")];
        main.emergency_contacts = vec![contact("Bea")];

        let mut dup = Worker::new(name("Dup"), Gender::Female);
        dup.identifiers = vec![
            shared_id,
            Identifier::new(IdentifierType::SSN, "urn:ssn".into(), "222".into()),
        ];
        dup.additional_names = vec![name("Alias")];
        dup.telecom = vec![phone("0100"), phone("0200")];
        dup.documents = vec![doc("P1"), doc("P2")];
        dup.emergency_contacts = vec![contact("Bea"), contact("Cal")];
        dup.tax_id = Some("TAX-9".into());
        let at = |line1: &str| crate::models::Address {
            use_type: None,
            line1: Some(line1.into()),
            line2: None,
            city: Some("York".into()),
            state: None,
            postal_code: None,
            country: Some("GB".into()),
        };
        main.addresses = vec![at("1 Shared Street")];
        dup.addresses = vec![at("1 Shared Street"), at("2 New Street")];

        let (merged, transferred) = transfer_worker_data(&main, &dup);
        assert_eq!(
            merged.identifiers.len(),
            2,
            "the shared identifier is not doubled"
        );
        assert_eq!(merged.telecom.len(), 2);
        assert_eq!(merged.documents.len(), 2);
        assert_eq!(merged.emergency_contacts.len(), 2);
        assert_eq!(merged.addresses.len(), 2, "a shared address is not doubled");
        assert_eq!(merged.tax_id.as_deref(), Some("TAX-9"));
        assert!(merged.additional_names.iter().any(|n| n.family == "Alias"));
        assert!(
            merged
                .additional_names
                .iter()
                .any(|n| n.family == "Dup" && matches!(n.use_type, Some(NameUse::Old)))
        );
        assert!(merged.links.iter().any(|l| l.other_worker_id == dup.id));
        assert_eq!(transferred["identifiers"].as_array().map(Vec::len), Some(1));
        assert_eq!(transferred["tax_id"], "TAX-9");

        // A survivor's own tax id is kept, and nothing is recorded as moved.
        main.tax_id = Some("TAX-1".into());
        let (merged, transferred) = transfer_worker_data(&main, &dup);
        assert_eq!(merged.tax_id.as_deref(), Some("TAX-1"));
        assert!(!transferred.contains_key("tax_id"));
    }
}

#[cfg(test)]
mod page_tests {
    use super::{
        CursorLimits, CursorPage, LIST_DEFAULT_LIMIT, MAX_LIMIT, PageError,
        REVIEW_QUEUE_DEFAULT_LIMIT, SEARCH_DEFAULT_LIMIT, StatusCode, invalid_page, limits,
        page_of, with_next,
    };

    fn parse_page(query: &str, page_limits: CursorLimits) -> Result<CursorPage, PageError> {
        let uri = format!("/api/workers{query}").parse().unwrap();
        page_of(&uri, page_limits)
    }

    #[test]
    fn a_page_takes_its_limit_or_refuses_it() {
        let list = limits(LIST_DEFAULT_LIMIT, MAX_LIMIT);
        assert_eq!(parse_page("", list).unwrap().limit(), LIST_DEFAULT_LIMIT);
        assert_eq!(
            parse_page(&format!("?limit={MAX_LIMIT}"), list)
                .unwrap()
                .limit(),
            MAX_LIMIT
        );
        let review = limits(REVIEW_QUEUE_DEFAULT_LIMIT, MAX_LIMIT);
        assert_eq!(
            parse_page("", review).unwrap().limit(),
            REVIEW_QUEUE_DEFAULT_LIMIT
        );
        for refused in [
            "?limit=0",
            "?limit=lots",
            &format!("?limit={}", MAX_LIMIT + 1),
        ] {
            let error = parse_page(refused, list).expect_err(refused);
            assert_eq!(
                invalid_page(&error).status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{refused}"
            );
        }
    }

    #[test]
    fn an_unsigned_cursor_is_refused() {
        let list = limits(LIST_DEFAULT_LIMIT, MAX_LIMIT);
        assert!(parse_page("?cursor=AQAAAAAAAAAK", list).is_err());
    }

    #[test]
    fn the_next_link_follows_more() {
        let uri = "/api/workers/search?q=ada&limit=2".parse().unwrap();
        let page = page_of(&uri, limits(SEARCH_DEFAULT_LIMIT, MAX_LIMIT)).unwrap();
        let body = || axum::response::IntoResponse::into_response(StatusCode::OK);
        let more = with_next(&page, true, body());
        let link = more.headers()["link"].to_str().unwrap();
        assert!(
            link.starts_with("</api/workers/search?q=ada&limit=2&cursor="),
            "{link}"
        );
        assert!(
            with_next(&page, false, body())
                .headers()
                .get("link")
                .is_none()
        );
    }
}
