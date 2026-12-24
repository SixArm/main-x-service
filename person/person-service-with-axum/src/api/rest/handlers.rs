//! Axum handler functions and their request/response DTOs.
//!
//! Each handler takes [`AppState`] plus extracted path/query/JSON inputs
//! and returns bare JSON ([`ok`](crate::api::ok)) or an RFC 9457 problem
//! ([`ApiProblem`](crate::api::ApiProblem)) with an appropriate HTTP status. The flow follows the create/match/merge/search pipelines:
//! validation, real-time duplicate detection, persistence via the
//! repository, and search-index synchronization. The `#[utoipa::path]`
//! attributes feed [`ApiDoc`] for OpenAPI/Swagger.

use crate::api::{ApiProblem, ok};
use axa::client::ClientAddr;
use axa::cursor_pagination::{CursorLimits, CursorPage, PageError};
use axa::extract::{Json, Path, Query};
use axum::extract::OriginalUri;
use axum::response::Response;
use axum::{extract::State, http::StatusCode, response::IntoResponse};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;
use uuid::Uuid;

use authentication_verifier::{Action, MaskPlan};

use super::auth::{
    AuthUser, MaybeAuthUser, audit_context_of, authorize_record, authorize_replacement,
    person_resource_attrs, read_visibility, require_auth,
};
use super::links;
use super::state::AppState;
use crate::compliance::disclosure::{self, AccessContext};
use crate::models::Person;

/// Body returned by the health-check endpoint.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Liveness status string (always `"healthy"` when reachable).
    pub status: String,
    /// Service name (`"person-service"`).
    pub service: String,
    /// Crate version from `CARGO_PKG_VERSION`.
    pub version: String,
}

/// Liveness probe; returns a static [`HealthResponse`].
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
        service: "person-service".to_string(),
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

/// Create-person request body (a flattened [`Person`]).
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePersonRequest {
    /// The person to create; flattened so the JSON is a bare Person.
    #[serde(flatten)]
    pub person: Person,
}

/// Validate, duplicate-check, persist, and index a new person.
///
/// Returns `422` on validation failure, `409` with candidate matches if
/// real-time duplicate detection fires, `201` on success.
#[utoipa::path(
    post,
    path = "/api/persons",
    tag = "persons",
    request_body = Person,
    responses(
        (status = 201, description = "Person created successfully"),
        (status = 409, description = "Potential duplicates detected"),
        (status = 422, description = "Validation error"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn create_person(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Json(mut payload): Json<Person>,
) -> impl IntoResponse {
    // Validate person data
    let validation_errors = crate::validation::validate_person(&payload);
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

    // Ensure person has a UUID
    if payload.id == Uuid::nil() {
        payload.id = Uuid::new_v4();
    }

    // Real-time duplicate detection before creation
    let duplicates = check_duplicates_internal(&state, &payload, &caller).await;
    if !duplicates.is_empty() {
        let dup_response = DuplicateCheckResponse {
            has_duplicates: true,
            potential_matches: duplicates,
        };
        let details = serde_json::to_value(&dup_response).ok();
        let mut error = ApiProblem::new(
            "duplicate_detected",
            "Potential duplicate persons found. Review matches before proceeding.",
        );
        error.errors = details;
        return error.respond(StatusCode::CONFLICT);
    }

    // Insert into database
    let ctx = audit_context_of(&caller, client);
    match state.person_repository.create(&payload, &ctx).await {
        Ok(person) => {
            // Index in search engine
            if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &person).await {
                crate::metrics::METRICS
                    .person_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to index person in search engine: {}", e);
            }

            ok(StatusCode::CREATED, person)
        }
        // Another person already holds a unique value, such as an
        // identifier's `(system, value)`.
        Err(crate::Error::Conflict(why)) => {
            ApiProblem::new("conflict", why).respond(StatusCode::CONFLICT)
        }
        Err(e) => {
            let error = ApiProblem::new("database_error", format!("Failed to create person: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Default page size for `GET /api/persons` and `GET /api/persons/search`.
pub const LIST_DEFAULT_LIMIT: u64 = 10;
/// Default page size for `GET /api/persons/search`.
pub const SEARCH_DEFAULT_LIMIT: u64 = 10;
/// Default page size for `GET /api/persons/review-queue`.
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

/// Query parameters for `GET /api/persons` (the plain collection list).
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

/// Paginated collection-list results body.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ListResponse {
    /// The persons on this page (possibly masked).
    pub persons: Vec<Person>,
    /// Count of persons in this page (not the global total — whether more
    /// follow is answered by the `Link: rel="next"` header).
    pub total: usize,
}

/// List every active person, database-backed and paginated by signed cursor.
///
/// This is the genuine "enumerate the collection" endpoint —
/// deliberately **not** built on the Tantivy search index the way
/// `/persons/search` is. A search index can legitimately drift from the
/// database (deletes/soft-deletes that predate a given index generation,
/// a dev index directory that outlives a database reset, a `q=*`
/// all-match query whose result window happens to land entirely on
/// stale entries) — see the postmortem in `CHANGELOG.md` under this
/// endpoint's entry. `list_persons` instead pages the repository
/// directly ([`crate::db::repositories::PersonRepository::list_active`],
/// ordered by `id` for stable pagination), so its answer is only ever as
/// stale as the database itself, never as stale as a second, independently
/// lifecycled copy of the data.
///
/// Returns `200` with a `Link: rel="next"` header while more rows follow
/// (`agents/share/restful.md`), and SEC-G3 record-level read authz/masking
/// applies to every returned row.
#[utoipa::path(
    get,
    path = "/api/persons",
    tag = "persons",
    params(ListQuery),
    responses(
        (status = 200, description = "Page of active persons", body = ListResponse),
        (status = 422, description = "Invalid limit or cursor"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn list_persons(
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
        "Person",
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
        .person_repository
        .list_active(page.limit().saturating_add(1), page.offset())
        .await
    {
        Ok(rows) => {
            // Decide `more_follow` before record-level visibility concealment
            // so a hidden row never prematurely terminates the cursor walk.
            let (rows, more_follow) = page.split(rows);
            // SEC-G3: the same per-record read authz/masking as search
            // results — an aggregate read must never reveal more than the
            // equivalent single `GET`.
            let persons: Vec<Person> = rows
                .into_iter()
                .filter_map(|person| {
                    shown(
                        &person,
                        read_visibility(&caller, &person).as_deref(),
                        params.mask_sensitive,
                    )
                })
                .collect();
            let response = ListResponse {
                total: persons.len(),
                persons,
            };
            with_next(&page, more_follow, ok(StatusCode::OK, response))
        }
        Err(e) => {
            let error = ApiProblem::new("database_error", format!("Failed to list persons: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Get a person by ID
#[utoipa::path(
    get,
    path = "/api/persons/{id}",
    tag = "persons",
    params(
        ("id" = Uuid, Path, description = "Person UUID")
    ),
    responses(
        (status = 200, description = "Person found"),
        (status = 404, description = "Person not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_person(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    match state.person_repository.get_by_id(&id).await {
        Ok(Some(person)) => {
            // Record-level ABAC: gate the read on the specific record's
            // attributes; honour a `mask` obligation by masking.
            match authorize_record(&caller, Action::Read, &person_resource_attrs(&person)) {
                Ok(obligations) => {
                    // Audited only once authorization has allowed the
                    // read: a denied request disclosed nothing, and
                    // recording it would pollute the §164.528 accounting
                    // with accesses that never happened.
                    if disclosure::record_access(
                        &state.audit_log,
                        "Person",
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
                        crate::privacy::mask_person_with_obligations(&person, &obligations, false);
                    ok(StatusCode::OK, body)
                }
                Err((status, reason)) => ApiProblem::new("forbidden", reason).respond(status),
            }
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Person with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve person: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Replace the stored person `person.id` names, once `caller` may
/// ([`authorize_replacement`]). The decision is on the row this locks and
/// then writes, so an edit committing in between cannot change what it was
/// about. The inner error is the refusal.
///
/// # Errors
///
/// [`crate::Error::PersonNotFound`] if the person is not live, or a database
/// error. Nothing is written then, nor on a refusal.
pub(crate) async fn replace_person(
    state: &AppState,
    caller: &MaybeAuthUser,
    person: &Person,
    ctx: &crate::db::AuditContext,
) -> crate::Result<Result<Person, (StatusCode, String)>> {
    let mut txn = state.db.begin().await?;
    let stored = crate::db::repositories::lock_live(&mut txn, person.id).await?;
    if let Err(refusal) = authorize_replacement(caller, &stored) {
        return Ok(Err(refusal));
    }
    let repo = &state.person_repository;
    let (saved, after) = repo.update_on(&mut txn, person, ctx).await?;
    txn.commit().await?;
    repo.after_commit(after).await;
    Ok(Ok(saved))
}

/// Update a person
#[utoipa::path(
    put,
    path = "/api/persons/{id}",
    tag = "persons",
    params(
        ("id" = Uuid, Path, description = "Person UUID")
    ),
    request_body = Person,
    responses(
        (status = 200, description = "Person updated successfully"),
        (status = 403, description = "Policy denied writing this record, or masks any of it for the caller"),
        (status = 404, description = "Person not found"),
        (status = 422, description = "Validation error"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn update_person(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Json(mut payload): Json<Person>,
) -> impl IntoResponse {
    // Validate
    let validation_errors = crate::validation::validate_person(&payload);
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

    // Ensure ID in path matches payload
    payload.id = id;

    let ctx = audit_context_of(&caller, client);
    match replace_person(&state, &caller, &payload, &ctx).await {
        Ok(Err((status, reason))) => ApiProblem::new("forbidden", reason).respond(status),
        Ok(Ok(person)) => {
            // Update search index
            if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &person).await {
                crate::metrics::METRICS
                    .person_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to update person in search engine: {}", e);
            }

            ok(StatusCode::OK, person)
        }
        Err(crate::Error::Conflict(why)) => {
            ApiProblem::new("conflict", why).respond(StatusCode::CONFLICT)
        }
        // Never stored, or deleted or erased by now.
        Err(crate::Error::PersonNotFound(_)) => {
            ApiProblem::new("not_found", format!("Person with id '{id}' not found"))
                .respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error = ApiProblem::new("database_error", format!("Failed to update person: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Delete a person (soft delete)
#[utoipa::path(
    delete,
    path = "/api/persons/{id}",
    tag = "persons",
    params(
        ("id" = Uuid, Path, description = "Person UUID")
    ),
    responses(
        (status = 204, description = "Person deleted successfully"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn delete_person(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    client: ClientAddr,
) -> impl IntoResponse {
    // Record-level ABAC on the stored record before deleting.
    match state.person_repository.get_by_id(&id).await {
        Ok(Some(person)) => {
            if let Err((status, reason)) =
                authorize_record(&caller, Action::Delete, &person_resource_attrs(&person))
            {
                return ApiProblem::new("forbidden", reason).respond(status);
            }
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Person with id '{id}' not found"));
            return error.respond(StatusCode::NOT_FOUND);
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve person: {e}"));
            return error.respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }

    let ctx = audit_context_of(&caller, client);
    match state.person_repository.delete(&id, &ctx).await {
        Ok(()) => {
            // Remove from search index
            if let Err(e) =
                crate::search::delete_off_runtime(&state.search_engine, &id.to_string()).await
            {
                crate::metrics::METRICS
                    .person_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to delete person from search engine: {}", e);
            }

            StatusCode::NO_CONTENT.into_response()
        }
        // Deleted or erased between the read above and the row lock.
        Err(crate::Error::PersonNotFound(_)) => {
            let error = ApiProblem::new("not_found", format!("Person with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error = ApiProblem::new("database_error", format!("Failed to delete person: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Search query parameters
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct SearchQuery {
    /// Search query string
    pub q: String,

    /// Page size (default: 10, max: 500; anything else is a `422`).
    /// Read from the URI by [`CursorPage::new`], declared here for the `OpenAPI` document.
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

/// SEC-G3 — how a single search hit should appear in the page, given the
/// caller's record-level read visibility and the client's `mask_sensitive`
/// request. Pure, so the concealment/masking decision is unit-tested apart
/// from the DB/search machinery.
///
/// `pub(crate)` (T-37) so the gRPC `ListPersons` RPC
/// (`crate::api::grpc::service`) can apply the exact same per-hit
/// disposition REST's `list_persons`/`search_persons` do, rather than
/// reimplementing the rule on a second surface.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResultDisposition {
    /// The caller may not read this record: omit it from the page so its
    /// existence is never revealed (concealment).
    Omit,
    /// Include the record, but masked (a `mask` obligation or the client's
    /// `mask_sensitive` request).
    Masked,
    /// Include the full record.
    Full,
}

/// Decide a search hit's disposition. `visibility` is
/// [`read_visibility`]'s result: `None` ⇒ denied (omit); `Some(obligations)`
/// ⇒ readable, masked if an obligation is `mask` **or** the client asked to
/// mask. When `PERSON_REQUIRE_AUTH` is off, `read_visibility` yields
/// `Some(vec![])`, so this collapses to "mask iff the client asked" —
/// exactly the pre-SEC-G3 behaviour.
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

/// Project `person` for list/search responses, or return `None` when omitted.
pub(crate) fn shown(
    person: &Person,
    visibility: Option<&[String]>,
    mask_sensitive: bool,
) -> Option<Person> {
    match search_result_disposition(visibility, mask_sensitive) {
        ResultDisposition::Omit => None,
        ResultDisposition::Masked => Some(crate::privacy::mask_person_with_obligations(
            person,
            visibility.unwrap_or(&[]),
            mask_sensitive,
        )),
        ResultDisposition::Full => Some(person.clone()),
    }
}

/// SEC-G3 for match candidates: the stored records a caller may see in a
/// `match`, `check-duplicates` or create-time `409` answer, by the same
/// [`search_result_disposition`] search uses. A record the policy denies
/// is dropped **before** it is scored, so it never reaches a match list,
/// a count, or the decision to answer `409`, and a caller cannot learn it
/// exists by probing for duplicates. Returns the readable candidates and
/// the per-id [`MaskPlan`] for candidates to show masked.
pub(crate) fn readable_candidates(
    candidates: Vec<Person>,
    visibility_of: impl Fn(&Person) -> Option<Vec<String>>,
) -> (Vec<Person>, std::collections::HashMap<Uuid, MaskPlan>) {
    let mut kept = Vec::with_capacity(candidates.len());
    let mut masked = std::collections::HashMap::new();
    for person in candidates {
        let Some(obligations) = visibility_of(&person) else {
            continue;
        };
        let plan = MaskPlan::from_obligations(&obligations);
        if !plan.is_empty() {
            masked.insert(person.id, plan);
        }
        kept.push(person);
    }
    (kept, masked)
}

/// One scored candidate as the caller may see it: masked according to its
/// [`MaskPlan`], with only the evidence aggregate, when `masked` holds its id (SEC-G3).
fn candidate_view(
    person: &Person,
    evidence: crate::matching::evidence::MatchEvidence,
    masked: &std::collections::HashMap<Uuid, MaskPlan>,
) -> (Person, crate::matching::evidence::MatchEvidence) {
    if let Some(plan) = masked.get(&person.id) {
        (
            crate::privacy::mask_person_with_plan(person, plan),
            evidence.aggregate_only(),
        )
    } else {
        (person.clone(), evidence)
    }
}

/// Paginated search results body.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResponse {
    /// The matched persons for this page (possibly masked).
    pub persons: Vec<Person>,
    /// Count of persons in this page (not the global total — whether more
    /// follow is answered by the `Link: rel="next"` header).
    pub total: usize,
    /// Echo of the query string searched.
    pub query: String,
}

/// Search for persons by signed cursor.
#[utoipa::path(
    get,
    path = "/api/persons/search",
    tag = "search",
    params(SearchQuery),
    responses(
        (status = 200, description = "Search results", body = SearchResponse),
        (status = 422, description = "Invalid limit or cursor"),
        (status = 500, description = "Search error")
    )
)]
pub async fn search_persons(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<SearchQuery>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    // Observed when it drops, on every way out.
    let _timer = crate::metrics::METRICS
        .person_search_duration_seconds
        .start_timer();
    let page = match page_of(&uri, limits(SEARCH_DEFAULT_LIMIT, MAX_LIMIT)) {
        Ok(page) => page,
        Err(refused) => return invalid_page(&refused),
    };

    // A search is a collection read: recorded against the nil id, because
    // it disclosed many records rather than one, and attributing it to any
    // single person would corrupt that person's §164.528 accounting.
    if disclosure::record_access(
        &state.audit_log,
        "Person",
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
    let person_ids = if params.fuzzy {
        state.search_engine.fuzzy_search(&params.q, total_needed)
    } else {
        state.search_engine.search(&params.q, total_needed)
    };

    match person_ids {
        Ok(ids) => {
            // Decide `more_follow` from the index hits before hydration/ABAC
            // so a deleted or hidden hit does not end the cursor walk early.
            let window: Vec<_> = ids
                .into_iter()
                .skip(page_offset)
                .take(page_limit.saturating_add(1))
                .collect();
            let (paginated_ids, more_follow) = page.split(window);

            // Fetch full person records from database
            let mut persons = Vec::new();
            for person_id_str in paginated_ids {
                let person_id = match Uuid::parse_str(&person_id_str) {
                    Ok(id) => id,
                    Err(e) => {
                        tracing::error!("Failed to parse person ID {}: {}", person_id_str, e);
                        continue;
                    }
                };

                match state.person_repository.get_by_id(&person_id).await {
                    Ok(Some(person)) => {
                        // SEC-G3: record-level read authz on every result, so
                        // an aggregate read never reveals more than the
                        // equivalent single `GET`.
                        if let Some(shown) = shown(
                            &person,
                            read_visibility(&caller, &person).as_deref(),
                            params.mask_sensitive,
                        ) {
                            persons.push(shown);
                        }
                    }
                    Ok(None) => {
                        tracing::warn!(
                            "Person {} found in search index but not in database",
                            person_id
                        );
                    }
                    Err(e) => {
                        tracing::error!("Failed to fetch person {}: {}", person_id, e);
                    }
                }
            }

            let response = SearchResponse {
                total: persons.len(),
                persons,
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

/// Match request payload: a probe person plus filter options.
#[derive(Debug, Deserialize, ToSchema)]
pub struct MatchRequest {
    /// Person to match against existing records
    #[serde(flatten)]
    pub person: Person,

    /// Minimum match score threshold (0.0 to 1.0)
    #[serde(default)]
    pub threshold: Option<f64>,

    /// Maximum number of matches to return
    #[serde(default = "default_match_limit")]
    pub limit: usize,
}

/// Default match-result limit (serde default for [`MatchRequest::limit`]).
fn default_match_limit() -> usize {
    10
}

/// One scored candidate in a match/duplicate-check response.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MatchResponse {
    /// The candidate person record.
    pub person: Person,
    /// Overall match score in `[0.0, 1.0]`.
    pub score: f64,
    /// Human label: `"certain"` / `"probable"` / `"possible"`.
    pub quality: String,
    /// How the match was produced (e.g. `"probabilistic"`).
    pub detection_method: String,
    /// Optional per-component score breakdown as JSON.
    pub score_breakdown: Option<serde_json::Value>,
    /// What the data proves about the pair, beside `score`: the
    /// matcher's Fellegi–Sunter evidence (`agents/share/match-evidence.md`).
    /// Component names and bits only, never a field value. Absent on JSON
    /// written before the field.
    #[serde(default)]
    pub evidence: crate::matching::evidence::MatchEvidence,
}

/// Wrapper holding all matches for a match request.
#[derive(Debug, Serialize, ToSchema)]
pub struct MatchResultsResponse {
    /// Scored candidates above the threshold, capped at the limit.
    pub matches: Vec<MatchResponse>,
    /// Count of returned matches.
    pub total: usize,
}

/// Match a person against existing records
#[utoipa::path(
    post,
    path = "/api/persons/match",
    tag = "matching",
    request_body = MatchRequest,
    responses(
        (status = 200, description = "Match results", body = MatchResultsResponse),
        (status = 500, description = "Matching error")
    )
)]
pub async fn match_person(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Json(payload): Json<MatchRequest>,
) -> impl IntoResponse {
    // Use search engine to get candidate persons (blocking)
    let candidate_ids = crate::matching::blocking::candidate_ids(
        state.person_repository.as_ref(),
        &state.search_engine,
        &payload.person,
        100,
    )
    .await;

    match candidate_ids {
        Ok(ids) => {
            // Fetch full person records from database
            let mut candidates = Vec::new();
            for person_id in ids {
                match state.person_repository.get_by_id(&person_id).await {
                    Ok(Some(person)) => candidates.push(person),
                    Ok(None) => {
                        tracing::warn!(
                            "Person {} found in search index but not in database",
                            person_id
                        );
                    }
                    Err(e) => {
                        tracing::error!("Failed to fetch person {}: {}", person_id, e);
                    }
                }
            }

            // SEC-G3: drop the candidates this caller may not read.
            let (candidates, masked) =
                readable_candidates(candidates, |p| read_visibility(&caller, p));

            // Run matcher on candidates
            let match_results = match state.matcher.find_matches(&payload.person, &candidates) {
                Ok(results) => results,
                Err(e) => {
                    let error = ApiProblem::new("match_error", format!("Matching failed: {e}"));
                    return error.respond(StatusCode::INTERNAL_SERVER_ERROR);
                }
            };

            crate::metrics::METRICS.record_match(match_results.iter().map(|m| m.score));
            // Filter by threshold if provided
            let threshold = payload.threshold.unwrap_or(0.5);
            let freqs = state.frequencies.current(&state.db);
            let matches: Vec<MatchResponse> = match_results
                .into_iter()
                .filter(|m| m.score >= threshold)
                // At most the match block, however many namesakes were scored.
                .take(payload.limit.min(100))
                .map(|m| {
                    let quality = crate::models::review_queue::match_quality_for_score(m.score);

                    let breakdown_json = serde_json::to_value(&m.breakdown).ok();
                    let evidence = crate::matching::evidence::pair_evidence(
                        &payload.person,
                        &m.person,
                        freqs.as_ref(),
                    );
                    let (person, evidence) = candidate_view(&m.person, evidence, &masked);

                    MatchResponse {
                        person,
                        score: m.score,
                        quality: quality.to_string(),
                        detection_method: "probabilistic".to_string(),
                        score_breakdown: breakdown_json,
                        evidence,
                    }
                })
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

/// Result of a duplicate check.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DuplicateCheckResponse {
    /// `true` if any candidate scored above the review threshold.
    pub has_duplicates: bool,
    /// The candidates that triggered the flag (score ≥ 0.7).
    pub potential_matches: Vec<MatchResponse>,
}

/// Shared duplicate-detection core for `create_person`,
/// `check_duplicates`, and (PRO-H11) the gRPC `CreatePerson` RPC — the
/// same real-time duplicate check on every surface that can create a
/// person, not a REST-only rule reimplemented for gRPC.
///
/// Blocks on the search index by family name + birth year, excludes the
/// probe's own id, scores candidates with the matcher, and returns those
/// at or above the 0.7 review threshold (max 10). Errors degrade to an
/// empty result rather than failing the caller.
pub(crate) async fn check_duplicates_internal(
    state: &AppState,
    person: &Person,
    caller: &MaybeAuthUser,
) -> Vec<MatchResponse> {
    let Ok(candidate_ids) = crate::matching::blocking::candidate_ids(
        state.person_repository.as_ref(),
        &state.search_engine,
        person,
        50,
    )
    .await
    else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    for pid in candidate_ids {
        if pid == person.id {
            continue; // Skip self
        }
        if let Ok(Some(found)) = state.person_repository.get_by_id(&pid).await {
            candidates.push(found);
        }
    }

    // SEC-G3: a candidate this caller may not read neither appears nor
    // makes a create a `409`.
    let (candidates, masked) = readable_candidates(candidates, |p| read_visibility(caller, p));

    let Ok(match_results) = state.matcher.find_matches(person, &candidates) else {
        return Vec::new();
    };

    // Return matches above the auto-review threshold (0.7), each with the
    // matcher's evidence (match-evidence.md §10 step 4). The 409 on create
    // is still decided on this list being non-empty, as before.
    let freqs = state.frequencies.current(&state.db);
    match_results
        .into_iter()
        .filter(|m| m.score >= 0.7)
        .take(10)
        .map(|m| {
            let quality = crate::models::review_queue::match_quality_for_score(m.score);
            let evidence =
                crate::matching::evidence::pair_evidence(person, &m.person, freqs.as_ref());
            let (candidate, evidence) = candidate_view(&m.person, evidence, &masked);

            MatchResponse {
                person: candidate,
                score: m.score,
                quality: quality.to_string(),
                detection_method: "duplicate_detection".to_string(),
                score_breakdown: serde_json::to_value(&m.breakdown).ok(),
                evidence,
            }
        })
        .collect()
}

/// Check for duplicates without creating a person
#[utoipa::path(
    post,
    path = "/api/persons/check-duplicates",
    tag = "deduplication",
    request_body = Person,
    responses(
        (status = 200, description = "Duplicate check results", body = DuplicateCheckResponse),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn check_duplicates(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Json(person): Json<Person>,
) -> impl IntoResponse {
    let matches = check_duplicates_internal(&state, &person, &caller).await;
    let response = DuplicateCheckResponse {
        has_duplicates: !matches.is_empty(),
        potential_matches: matches,
    };
    ok(StatusCode::OK, response)
}

// ─── Record Merging ─────────────────────────────────────────────────────────

/// Fold the `duplicate` record's data into a clone of `main`.
///
/// Transfers non-duplicate identifiers, additional names (plus the
/// duplicate's primary name as an `Old` alias), addresses, contacts,
/// documents, emergency contacts, and `tax_id`, and appends a `Replaces`
/// link. Returns the merged person and a JSON map snapshot of the
/// transferred identifiers / tax id.
fn merge_duplicate_into_main(
    main: &Person,
    duplicate: &Person,
) -> (Person, serde_json::Map<String, serde_json::Value>) {
    let mut merged = main.clone();
    let mut transferred = serde_json::Map::new();

    // Transfer identifiers not already present
    for id in &duplicate.identifiers {
        if !merged.identifiers.iter().any(|existing| {
            existing.value == id.value && existing.identifier_type == id.identifier_type
        }) {
            merged.identifiers.push(id.clone());
            transferred
                .entry("identifiers".to_string())
                .or_insert_with(|| serde_json::Value::Array(vec![]))
                .as_array_mut()
                .expect("identifiers entry was just inserted as an array")
                .push(serde_json::to_value(id).unwrap_or_default());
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
    merged.links.push(crate::models::PersonLink {
        other_person_id: duplicate.id,
        link_type: crate::models::LinkType::Replaces,
    });

    (merged, transferred)
}

/// What [`merge_under_lock`] committed.
struct MergedUnderLock {
    /// The survivor as stored.
    merged: Person,
    /// The duplicate as it stood under the lock.
    duplicate: Person,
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
        ApiProblem::new("database_error", format!("Failed to merge persons: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR)
    };
    let missing = |which: &str, id: Uuid| {
        ApiProblem::new("not_found", format!("{which} person {id} not found"))
            .respond(StatusCode::NOT_FOUND)
    };
    let mut txn = state.db.begin().await.map_err(|e| failed(&e))?;
    let (main, duplicate) = state
        .person_repository
        .lock_for_merge(&mut txn, &req.main_person_id, &req.duplicate_person_id)
        .await
        .map_err(|e| failed(&e))?;
    let main = main.ok_or_else(|| missing("Main", req.main_person_id))?;
    let duplicate = duplicate.ok_or_else(|| missing("Duplicate", req.duplicate_person_id))?;

    // Both records are changed, so the policy must allow it on each.
    for record in [&main, &duplicate] {
        authorize_record(caller, Action::Destructive, &person_resource_attrs(record))
            .map_err(|(status, reason)| ApiProblem::new("forbidden", reason).respond(status))?;
    }

    let (merged, transferred) = merge_duplicate_into_main(&main, &duplicate);
    let write = crate::db::repositories::MergeWrite {
        survivor: &main,
        duplicate: &duplicate,
        merged: &merged,
    };
    let merged = state
        .person_repository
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

/// Merge two person records
#[utoipa::path(
    post,
    path = "/api/persons/merge",
    tag = "deduplication",
    request_body = crate::models::MergeRequest,
    responses(
        (status = 200, description = "Merge completed", body = crate::models::MergeResponse),
        (status = 403, description = "Policy denied merging one of these records"),
        (status = 404, description = "Person not found"),
        (status = 500, description = "Merge error")
    )
)]
/// Fold a duplicate record into a main record.
///
/// Transfers non-duplicate identifiers, names (the duplicate's primary
/// name becomes an `Old` alias), addresses, contacts, documents,
/// emergency contacts, and tax id; adds a `Replaces` link; updates and
/// re-indexes main; soft-deletes and de-indexes the duplicate; publishes
/// a `Merged` event; and returns a [`MergeRecord`](crate::models::MergeRecord)
/// snapshot of what was transferred. `404` if either id is missing or no
/// longer live. The returned survivor is masked as `GET` masks it for this
/// caller, and is `null` where the policy denies the read; the transferred
/// values are `null` where the caller's read of either record is masked or
/// denied.
pub async fn merge_persons(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Json(req): Json<crate::models::MergeRequest>,
) -> impl IntoResponse {
    // SEC-B5: a record cannot be merged into itself. Without this guard,
    // `main == duplicate` applies the survivor and then soft-deletes the
    // *same* id, tombstoning the record and destroying its data. Reject
    // before any fetch (mirrors the case service's equal-pid `422`).
    if req.main_person_id == req.duplicate_person_id {
        return ApiProblem::new(
            "invalid_merge",
            "main_person_id and duplicate_person_id must differ".to_string(),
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
        .person_repository
        .merge_committed(merged.id, duplicate.id);

    // Remove duplicate from search index
    if let Err(e) =
        crate::search::delete_off_runtime(&state.search_engine, &duplicate.id.to_string()).await
    {
        crate::metrics::METRICS
            .person_search_index_failures_total
            .inc();
        tracing::warn!("Failed to remove duplicate from search index: {}", e);
    }

    // Update search index for main
    if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &merged).await {
        crate::metrics::METRICS
            .person_search_index_failures_total
            .inc();
        tracing::warn!("Failed to update search index for merged person: {}", e);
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
        main_person_id: merged.id,
        duplicate_person_id: duplicate.id,
        status: crate::models::MergeStatus::Completed,
        merged_by: req.merged_by,
        merge_reason: req.merge_reason,
        match_score: None,
        transferred_data,
        merged_at: Utc::now(),
    };

    let response = crate::models::MergeResponse {
        merge_record,
        main_person: shown.map(|obligations| {
            crate::privacy::mask_person_with_obligations(&merged, &obligations, false)
        }),
    };

    ok(StatusCode::OK, response)
}

// ─── Batch Deduplication ────────────────────────────────────────────────────

/// Most records one batch-deduplicate request takes as probes.
const DEDUPLICATE_PAGE_MAX: usize = 1_000;

/// Run batch deduplication across all persons
#[utoipa::path(
    post,
    path = "/api/persons/deduplicate",
    tag = "deduplication",
    request_body = crate::models::BatchDeduplicationRequest,
    responses(
        (status = 200, description = "Deduplication results", body = crate::models::BatchDeduplicationResponse),
        (status = 500, description = "Internal server error")
    )
)]
/// Scan a page of active persons and queue likely duplicates for review.
///
/// Each probe in the page is compared with the records that follow it and
/// its blocked candidates; `seen_pairs` keeps each pair once.
/// Pairs at/above `auto_merge_threshold` **with proven evidence** are
/// marked `AutoMerged`; every other pair at/above `threshold` is queued
/// `Pending`, including a `consistent` or `contradicted` pair whatever its
/// score (`agents/share/match-evidence.md` §4). Evidence is computed
/// through the adapter and the matcher, with value frequencies counted
/// over the records this scan loaded. Does not itself merge — it only
/// produces review-queue items.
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
        match state.person_repository.row_exists(&after).await {
            Ok(true) => {}
            Ok(false) => {
                return ApiProblem::new("validation", "after names no person")
                    .respond(StatusCode::UNPROCESSABLE_ENTITY);
            }
            Err(e) => {
                return ApiProblem::new("database_error", format!("Failed to list persons: {e}"))
                    .respond(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    }
    // One more than the scan takes, to tell whether any are left.
    let take = u64::try_from(limit).unwrap_or(u64::MAX);
    let mut persons = match state
        .person_repository
        .list_active_after(req.after, take + 1)
        .await
    {
        Ok(p) => p,
        Err(e) => {
            return ApiProblem::new("database_error", format!("Failed to list persons: {e}"))
                .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let more = persons.len() > limit;
    persons.truncate(limit);
    let next_after = if more {
        persons.last().map(|record| record.id)
    } else {
        None
    };
    let all_records_scanned = req.after.is_none() && !more;
    let persons_scanned = persons.len();
    let all_pairs_compared =
        all_records_scanned && req.max_candidates.saturating_add(1) >= persons_scanned;
    // Value frequencies from the records the scan loaded (§7): none below
    // MIN_FREQUENCY_POPULATION, where a share would be noise.
    let freqs = crate::matching::evidence::ValueFrequencySource::from_persons(&persons);
    // Unless every pair is scored anyway, also score each probe against its
    // blocked candidates, wherever they are (as `check-duplicates` does).
    let mut blocked: Vec<Vec<usize>> = vec![Vec::new(); persons_scanned];
    if !all_pairs_compared {
        // Where each record was loaded to.
        let mut at: std::collections::HashMap<Uuid, usize> =
            persons.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        for (i, found) in blocked.iter_mut().enumerate() {
            let ids = match crate::matching::blocking::candidate_ids(
                state.person_repository.as_ref(),
                &state.search_engine,
                &persons[i],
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
                    match state.person_repository.get_by_id(&id).await {
                        Ok(Some(record)) => {
                            at.insert(id, persons.len());
                            persons.push(record);
                            persons.len() - 1
                        }
                        // Deleted, or the index lags the table.
                        Ok(None) => continue,
                        Err(e) => {
                            return ApiProblem::new(
                                "database_error",
                                format!("Failed to read person: {e}"),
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

    for (i, person) in persons.iter().take(persons_scanned).enumerate() {
        // Compare with subsequent persons to avoid duplicate pairs
        // The window of records that follow it in the page, then the blocked
        // candidates that window leaves out.
        let window =
            i + 1..persons_scanned.min(i.saturating_add(req.max_candidates).saturating_add(1));
        let candidates: Vec<_> = window
            .clone()
            .chain(blocked[i].iter().copied().filter(|j| !window.contains(j)))
            .map(|j| persons[j].clone())
            .collect();

        if candidates.is_empty() {
            continue;
        }

        // Score every pair and filter on the request's own threshold.
        // `find_matches` drops anything under the matcher's configured
        // threshold first, so a request for a lower one changed nothing.
        let matches = candidates
            .iter()
            .filter_map(|c| state.matcher.match_persons(person, c).ok());

        for m in matches {
            if m.score < req.threshold {
                continue;
            }

            // Normalize pair order to avoid duplicates
            let pair = if person.id < m.person.id {
                (person.id, m.person.id)
            } else {
                (m.person.id, person.id)
            };

            if !seen_pairs.insert(pair) {
                continue;
            }

            let quality = crate::models::review_queue::match_quality_for_score(m.score);

            // The auto-merge gate: score alone is not enough. Only a pair
            // whose evidence is `proven` may be flagged for an automatic
            // merge; `consistent` (e.g. name + birth date only, which twins
            // share) and `contradicted` pairs go to a person (§4).
            let evidence = crate::matching::evidence::pair_evidence(person, &m.person, &freqs);
            let status = if crate::matching::evidence::auto_merge_permitted(
                m.score,
                req.auto_merge_threshold,
                &evidence,
            ) {
                crate::models::ReviewStatus::AutoMerged
            } else {
                crate::models::ReviewStatus::Pending
            };

            review_items.push(crate::models::ReviewQueueItem {
                id: Uuid::new_v4(),
                person_id_a: person.id,
                person_id_b: m.person.id,
                match_score: m.score,
                match_quality: quality.to_string(),
                detection_method: "batch_deduplication".to_string(),
                score_breakdown: serde_json::to_value(&m.breakdown).ok(),
                evidence: Some(evidence),
                status,
                provenance: "operator".to_string(),
                reviewed_by: None,
                created_at: Utc::now(),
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
            record_id_a: r.person_id_a,
            record_id_b: r.person_id_b,
            match_score: r.match_score,
            match_quality: r.match_quality.clone(),
            detection_method: r.detection_method.clone(),
            score_breakdown: r.score_breakdown.clone(),
            evidence: r
                .evidence
                .as_ref()
                .and_then(crate::matching::evidence::MatchEvidence::to_json),
            status: review_status_token(&r.status).to_string(),
            provenance: r.provenance.clone(),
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
        persons_scanned,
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
        person_id_a: row.record_id_a,
        person_id_b: row.record_id_b,
        match_score: row.match_score,
        match_quality: row.match_quality.clone(),
        detection_method: row.detection_method.clone(),
        score_breakdown: row.score_breakdown.clone(),
        evidence: row
            .evidence
            .clone()
            .and_then(|v| serde_json::from_value(v).ok()),
        status: parse_review_status(&row.status),
        provenance: row.provenance.clone(),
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
    path = "/api/persons/review-queue",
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
    path = "/api/persons/review-queue/{id}/decision",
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
    client: ClientAddr,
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
            // A decision is a review-state mutation: record it on the
            // audit trail (actor = the verified caller, else "system").
            let ctx = audit_context_of(&caller, client);
            if let Err(e) = state
                .audit_log
                .log_action_on(
                    &state.db,
                    "review_decision",
                    "review_queue",
                    id,
                    None,
                    Some(serde_json::json!({ "status": token })),
                    &ctx,
                )
                .await
            {
                tracing::warn!("review-decision audit write failed: {e}");
            }

            // T-32 (`agents/share/cross-service-linking.md` §5.2,
            // `link-graph-service-with-axum/spec/16-open-questions.md`
            // OQ-9(b)): a decision on a matcher-suggested cross-service
            // `same_identity` row also promotes or withdraws the
            // underlying `entity_links` edge — "promotion IS the
            // existing person link-write path", not a new endpoint.
            // Gated on BOTH `provenance` and `detection_method` so an
            // ordinary within-entity decision (`operator` / `import`
            // provenance, or any future reuse of `matcher_suggested` for
            // something else) is completely unaffected. Best-effort: the
            // review decision itself has already succeeded by this
            // point, so a failure here is logged, not surfaced as an
            // error response — matching this handler's existing
            // best-effort audit-write posture just above.
            if row.provenance == "matcher_suggested"
                && row.detection_method == "cross_service_same_identity"
            {
                let actor = reviewed_by.as_deref();
                let outcome = match req.status {
                    crate::models::ReviewDecision::Confirmed => {
                        links::promote_cross_service_link(
                            &state,
                            row.record_id_a,
                            row.record_id_b,
                            actor,
                        )
                        .await
                    }
                    crate::models::ReviewDecision::Rejected => {
                        links::reject_cross_service_link(
                            &state,
                            row.record_id_a,
                            row.record_id_b,
                            actor,
                        )
                        .await
                    }
                };
                match outcome {
                    Ok(None) => tracing::warn!(
                        review_id = %id,
                        person_id = %row.record_id_a,
                        worker_id = %row.record_id_b,
                        "T-32: no matching person/edge found to promote/reject \
                         (person deleted, or the edge was already withdrawn)"
                    ),
                    Err(e) => tracing::warn!(
                        review_id = %id,
                        "T-32: failed to promote/reject the cross-service link: {e}"
                    ),
                    Ok(Some(_)) => {}
                }
            }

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

/// Export all data for a person (GDPR right of access)
#[utoipa::path(
    get,
    path = "/api/persons/{id}/export",
    tag = "privacy",
    params(
        ("id" = Uuid, Path, description = "Person UUID")
    ),
    responses(
        (status = 200, description = "Person data export"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 404, description = "Person not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn export_person_data(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    match state.person_repository.get_by_id(&id).await {
        Ok(Some(person)) => {
            // The same record-level decision and mask as `GET /{id}`,
            // before the access is recorded.
            let obligations =
                match authorize_record(&caller, Action::Read, &person_resource_attrs(&person)) {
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
                "Person",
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
            let shown = crate::privacy::mask_person_with_obligations(&person, &obligations, false);
            let export = crate::privacy::export_person_data(&shown);
            ok(StatusCode::OK, export)
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Person with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve person: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Get a person with sensitive data masked
#[utoipa::path(
    get,
    path = "/api/persons/{id}/masked",
    tag = "privacy",
    params(
        ("id" = Uuid, Path, description = "Person UUID")
    ),
    responses(
        (status = 200, description = "Masked person data"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 404, description = "Person not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_person_masked(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> impl IntoResponse {
    match state.person_repository.get_by_id(&id).await {
        Ok(Some(person)) => {
            let obligations =
                match authorize_record(&caller, Action::Read, &person_resource_attrs(&person)) {
                    Ok(obligations) => obligations,
                    Err((status, reason)) => {
                        return ApiProblem::new("forbidden", reason).respond(status);
                    }
                };
            // A masked read is still a read: §164.312(b) records activity,
            // not just full disclosure.
            if disclosure::record_access(
                &state.audit_log,
                "Person",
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
            let masked = crate::privacy::mask_person_with_obligations(&person, &obligations, true);
            ok(StatusCode::OK, masked)
        }
        Ok(None) => {
            let error = ApiProblem::new("not_found", format!("Person with id '{id}' not found"));
            error.respond(StatusCode::NOT_FOUND)
        }
        Err(e) => {
            let error =
                ApiProblem::new("database_error", format!("Failed to retrieve person: {e}"));
            error.respond(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

// ─── Audit Log Endpoints ────────────────────────────────────────────────────

/// Audit log query parameters
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct AuditLogQuery {
    /// Maximum number of results (default: 50, max: 500)
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
}

/// Query parameters of `GET /api/records/verify`.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct RecordsVerifyQuery {
    /// Records per request (default: 50, max: 500)
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
    /// Walk the records in id order, after this id. The nil UUID starts.
    /// Absent: the most recently changed records.
    pub after: Option<Uuid>,
}

/// Query parameters of `GET /api/audit/verify`.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct AuditVerifyQuery {
    /// Rows per request (default: 50, max: 10000)
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
    /// Walk the chain forwards, after this `seq`. 0 starts. Absent: the
    /// newest rows.
    pub after: Option<i64>,
}

/// Default audit-log result limit (serde default for the `limit` fields).
fn default_audit_limit() -> i64 {
    50
}

/// The record-level decision on the **stored** person `id`, soft-deleted
/// and erased rows included, for the handlers that outlive the record: its
/// audit trail and its erasure. `get_by_id` hides those rows.
///
/// Where no row is stored there are no attributes to decide on, so the
/// caller must hold the destructive permission whatever `action` was asked
/// for. Loads nothing and allows when `PERSON_REQUIRE_AUTH` is off.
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
        Ok(Some(person)) => authorize_record(caller, action, &person_resource_attrs(&person)),
        Ok(None) => authorize_record(caller, Action::Destructive, &BTreeMap::new()),
        Err(e) => {
            return Err(ApiProblem::new(
                "database_error",
                format!("Failed to retrieve person: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR));
        }
    };
    decision.map_err(|(status, reason)| ApiProblem::new("forbidden", reason).respond(status))
}

/// The decision for an audit list that spans records. There is no one
/// record to decide on and the rows carry value snapshots, so it takes the
/// destructive permission, as the bulk links pull does. Allows when
/// `PERSON_REQUIRE_AUTH` is off.
fn authorize_audit_list(caller: &MaybeAuthUser) -> Result<(), Response> {
    authorize_record(caller, Action::Destructive, &BTreeMap::new())
        .map(|_| ())
        .map_err(|(status, reason)| ApiProblem::new("forbidden", reason).respond(status))
}

/// Get audit logs for a specific person
///
/// Takes the same record-level decision as reading the record, on the
/// stored row, so the trail of a soft-deleted person is still readable by a
/// caller the policy allows. Any `mask` obligation withholds the
/// `old_values` / `new_values` snapshots, which hold the record unmasked.
#[utoipa::path(
    get,
    path = "/api/persons/{id}/audit",
    tag = "audit",
    params(
        ("id" = Uuid, Path, description = "Person UUID"),
        AuditLogQuery
    ),
    responses(
        (status = 200, description = "Audit logs retrieved successfully"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 500, description = "Database error")
    )
)]
pub async fn get_person_audit_logs(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(params): Query<AuditLogQuery>,
    caller: MaybeAuthUser,
) -> impl IntoResponse {
    let limit = params.limit.min(500);

    let obligations = match authorize_stored(&state, &caller, Action::Read, id).await {
        Ok(obligations) => obligations,
        Err(refusal) => return refusal,
    };
    let withhold = !MaskPlan::from_obligations(&obligations).is_empty();

    match state
        .audit_log
        .get_logs_for_entity("Person", id, u64::try_from(limit).unwrap_or(0))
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

/// Erase a person under GDPR Art. 17.
///
/// `POST /api/persons/{id}/erase` — destroys the person's child rows
/// (names, identifiers, addresses, contacts, documents, emergency
/// contacts, photos, links, match scores), scrubs the parent row's own
/// personal fields, retires the record, withdraws its cross-service
/// links, destroys the content of every audit row about it, and appends a
/// chained `erased` accountability row. The audit hash chain keeps
/// verifying, because redaction preserves each row's stored hash and
/// linkage (see [`crate::compliance::erasure`]).
///
/// It also deletes the published `event_outbox` rows about the person and
/// blanks the name in the unpublished ones, which still ship. It does
/// **not** cascade to merged records: `also_held_by` in the outcome lists
/// every other record connected to this one by merges that is not erased,
/// and the erasure is complete only when the caller has erased each.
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
    path = "/api/persons/{id}/erase",
    tag = "privacy",
    params(("id" = Uuid, Path, description = "Person UUID")),
    responses(
        (status = 200, description = "Erasure outcome"),
        (status = 403, description = "Policy denied this destructive action"),
        (status = 500, description = "Database error")
    )
)]
pub async fn erase_person(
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
            .person_search_index_failures_total
            .inc();
        tracing::error!(%e, person_id = %id, "erased the record but failed to drop it from the search index");
    }

    let value = serde_json::to_value(&outcome).unwrap_or_else(|_| serde_json::json!({}));
    ok(StatusCode::OK, value)
}

/// Accounting of disclosures for one person (HIPAA §164.528).
///
/// `GET /api/persons/{id}/audit/disclosures` — every audit row for this
/// person classified as an outward **disclosure** rather than an internal
/// access, newest first.
///
/// Gated by the same record-level authorization as reading the record:
/// learning who a record was disclosed to reveals that the record
/// exists, so the accounting cannot be more open than the record it
/// describes. Like the per-person audit trail, it answers for a
/// soft-deleted or erased person, decides an id with no stored row as a
/// destructive action, and withholds `old_values` / `new_values` under any
/// `mask` obligation.
///
/// The response states whether read-auditing is switched on. Without
/// that caveat the endpoint is actively misleading: with
/// `PERSON_AUDIT_READS` off an empty list means "reads are not being
/// recorded", not "this record was never disclosed", and §164.528 is a
/// question a patient is entitled to a truthful answer to.
#[utoipa::path(
    get,
    path = "/api/persons/{id}/audit/disclosures",
    tag = "audit",
    params(
        ("id" = Uuid, Path, description = "Person UUID"),
        AuditLogQuery
    ),
    responses(
        (status = 200, description = "Accounting of disclosures"),
        (status = 403, description = "Policy denied reading this record"),
        (status = 500, description = "Database error")
    )
)]
pub async fn get_person_disclosures(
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
                        "INCOMPLETE — PERSON_AUDIT_READS is off, so read disclosures are not \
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

/// Verify row-level record integrity across a page of person records.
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
    params(RecordsVerifyQuery),
    responses(
        (status = 200, description = "Record integrity report"),
        (status = 500, description = "Database error")
    )
)]
pub async fn verify_record_integrity(
    State(state): State<AppState>,
    Query(params): Query<RecordsVerifyQuery>,
) -> impl IntoResponse {
    // Verification is O(rows) with a SHA-256 and a record assembly each,
    // so an unbounded limit is a CPU denial-of-service (SEC-M1).
    let limit = params.limit.clamp(1, 500);

    // One row more than the page, to know whether another page follows.
    let read = match params.after {
        Some(after) => {
            crate::db::repositories::rows_for_verification_after(&state.db, after, limit + 1).await
        }
        None => crate::db::repositories::rows_for_verification(&state.db, limit).await,
    };
    let mut next_after = None;
    let rows = match read {
        Ok(mut rows) => {
            let size = usize::try_from(limit).unwrap_or(usize::MAX);
            if rows.len() > size {
                rows.truncate(size);
                next_after = rows.last().map(|r| r.id);
            }
            rows
        }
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
        let stored = row.content_hash;
        let stored_sha3 = row.content_hash_sha3;
        let stored_mac = row.content_mac;
        let deleted_micros = row.deleted_at.map(|d| d.timestamp_micros());
        match crate::db::repositories::read_for_verification(&state.db, id).await {
            Ok(Some(person)) => {
                records.push(crate::compliance::record_integrity::StoredRecord {
                    person,
                    sha256: stored,
                    sha3: stored_sha3,
                    mac: stored_mac,
                    deleted_at_micros: deleted_micros,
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

    let report = crate::compliance::record_integrity::verify(&records);
    let interpretation = if report.verified {
        "no record in the verified window differs from its stored hash; this attests to the \
         person records, not to the audit trail — see /api/audit/verify for that"
    } else {
        "a mismatch means the record's content changed without the service rehashing it — \
         either an out-of-band SQL edit, or a write path that forgot to rehash; investigate \
         the named ids against the audit trail"
    };
    let mut body = serde_json::json!({
        "limit": limit,
        "verified": report.verified,
        "records": report.records,
        "intact": report.intact,
        "unhashed": report.unhashed,
        "mismatched": report.mismatched,
        "interpretation": interpretation,
    });
    // Present, `null` on the last page, only when walking.
    if params.after.is_some() {
        body["next_after"] = serde_json::json!(next_after);
    }
    ok(StatusCode::OK, body)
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
        Ok(None) => ok(StatusCode::NO_CONTENT, serde_json::Value::Null),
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
/// Attests to the **audit trail** only, not to the `persons` rows; the
/// response says so, because the difference matters to whoever reads it.
#[utoipa::path(
    get,
    path = "/api/audit/verify",
    tag = "audit",
    params(AuditVerifyQuery),
    responses(
        (status = 200, description = "Chain verification report"),
        (status = 500, description = "Database error")
    )
)]
pub async fn verify_audit_chain(
    State(state): State<AppState>,
    Query(params): Query<AuditVerifyQuery>,
) -> impl IntoResponse {
    // Verification is O(rows) with a SHA-256 each, so an unbounded limit
    // is a CPU denial-of-service (the SEC-M1 bound-every-input rule).
    let limit = u64::try_from(params.limit).unwrap_or(1000).clamp(1, 10_000);
    let verified = match params.after {
        Some(after) => state.audit_log.verify_chain_after(after, limit).await,
        None => state
            .audit_log
            .verify_chain(limit)
            .await
            .map(|report| Some((report, None))),
    };
    match verified {
        Ok(None) => ApiProblem::new(
            "unknown_cursor",
            "no audit row has the `after` seq, so the link into this page cannot be checked",
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY),
        Ok(Some((report, next_after))) => {
            let interpretation = if report.verified {
                "no break detected in the verified window; this attests to the audit trail \
                 only, not to the person records"
            } else {
                "a break means rows were inserted, deleted, reordered, or edited since they \
                 were written — investigate the named seq/id; a concurrent audit write on a \
                 pooled connection can also fork the chain, which reports as a linkage break"
            };
            let mut body = serde_json::json!({
                "limit": limit,
                "verified": report.verified,
                "rows": report.rows,
                "intact": report.intact,
                "redacted": report.redacted,
                "unchained": report.unchained,
                "head": report.head,
                "breaks": report.breaks,
                "interpretation": interpretation,
            });
            if params.after.is_some() {
                body["next_after"] = serde_json::json!(next_after);
            }
            ok(StatusCode::OK, body)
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
/// retryable. Only reachable when `PERSON_AUDIT_FAIL_CLOSED` is on.
fn audit_unavailable() -> Response {
    ApiProblem::new(
        "audit_unavailable",
        "the access could not be recorded in the audit trail, so the read was refused",
    )
    .respond(StatusCode::SERVICE_UNAVAILABLE)
}

/// Get recent audit logs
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

/// User audit log query parameters
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct UserAuditLogQuery {
    /// User ID to filter by
    pub user_id: String,

    /// Maximum number of results (default: 50, max: 500)
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
}

/// Get audit logs by user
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
            retention: crate::compliance::retention::posture(),
            not_claimed: vec![
                "Enforcement of a cross-border block: the residency declaration \
                 records an export leaving the region as a transfer, it does not \
                 refuse it.",
                "IEC 62304 safety classification: serving a FHIR Patient representation \
                 does not make this a medical device. No output drives an individual's \
                 treatment and no patient's clinical progress is tracked here \
                 (compliance-for-healthcare.md §2.4).",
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
/// `PERSON_REQUIRE_AUTH` off, when the guard lets everyone through.
pub async fn compliance_sbom(_caller: AuthUser) -> impl IntoResponse {
    (StatusCode::OK, Json(crate::compliance::soup::sbom()))
}

#[cfg(test)]
mod tests {
    use super::{
        ComplianceIdentification, CursorLimits, CursorPage, LIST_DEFAULT_LIMIT, MAX_LIMIT,
        PageError, Person, REVIEW_QUEUE_DEFAULT_LIMIT, ResultDisposition, SEARCH_DEFAULT_LIMIT,
        StatusCode, Uuid, invalid_page, limits, page_of, readable_candidates,
        search_result_disposition, with_next,
    };

    /// The identification names the service and carries build provenance.
    #[test]
    fn compliance_identification_carries_provenance() {
        let id = ComplianceIdentification::current();
        assert_eq!(id.service, "person-service");
        assert!(!id.build.version.is_empty());
    }

    /// What is *not* claimed is stated explicitly. An assessment reading
    /// this endpoint should not have to infer the absence of a
    /// medical-device classification from its absence in the JSON —
    /// especially here, where the crate does serve FHIR `Patient` and the
    /// inference could easily run the other way.
    #[test]
    fn compliance_identification_states_what_is_not_claimed() {
        let id = ComplianceIdentification::current();
        assert!(
            id.not_claimed.iter().any(|c| c.contains("IEC 62304")),
            "the absent safety classification must be stated, not merely omitted"
        );
        assert!(id.not_claimed.iter().any(|c| c.contains("R4 + US Core")));
    }

    fn parse_page(query: &str, page_limits: CursorLimits) -> Result<CursorPage, PageError> {
        let uri = format!("/api/persons{query}").parse().unwrap();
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
        let uri = "/api/persons/search?q=ada&limit=2".parse().unwrap();
        let page = page_of(&uri, limits(SEARCH_DEFAULT_LIMIT, MAX_LIMIT)).unwrap();
        let body = || axum::response::IntoResponse::into_response(StatusCode::OK);
        let more = with_next(&page, true, body());
        let link = more.headers()["link"].to_str().unwrap();
        assert!(
            link.starts_with("</api/persons/search?q=ada&limit=2&cursor="),
            "{link}"
        );
        assert!(
            with_next(&page, false, body())
                .headers()
                .get("link")
                .is_none()
        );
    }

    /// SEC-G3: the per-result concealment/masking decision.
    #[test]
    fn readable_candidates_drops_denied_and_marks_masked() {
        use crate::models::{Gender, HumanName};
        let person = |family: &str| {
            Person::new(
                HumanName {
                    use_type: None,
                    family: family.to_string(),
                    given: vec!["Avery".to_string()],
                    prefix: vec![],
                    suffix: vec![],
                },
                Gender::Female,
            )
        };
        let (denied, masked, field_masked, full) = (
            person("Denied"),
            person("Masked"),
            person("FieldMasked"),
            person("Full"),
        );
        let (denied_id, masked_id, field_masked_id, full_id) =
            (denied.id, masked.id, field_masked.id, full.id);
        let (kept, masked_plans) =
            readable_candidates(vec![denied, masked, field_masked, full], |p| {
                match p.name.family.as_str() {
                    "Denied" => None,
                    "Masked" => Some(vec!["mask".to_string()]),
                    "FieldMasked" => Some(vec!["mask:identifiers".to_string()]),
                    _ => Some(vec![]),
                }
            });
        let kept_ids: Vec<Uuid> = kept.iter().map(|p| p.id).collect();
        assert_eq!(
            kept_ids,
            vec![masked_id, field_masked_id, full_id],
            "the denied candidate is dropped"
        );
        assert!(!kept_ids.contains(&denied_id));
        assert!(masked_plans.get(&masked_id).is_some_and(|p| p.mask_all));
        assert!(
            masked_plans
                .get(&field_masked_id)
                .is_some_and(|p| !p.mask_all && p.masks_group("identifiers"))
        );
        assert!(!masked_plans.contains_key(&full_id));

        // With enforcement off every candidate reads as `Some(vec![])`.
        let (kept, masked_plans) =
            readable_candidates(vec![person("A"), person("B")], |_| Some(vec![]));
        assert_eq!(kept.len(), 2);
        assert!(masked_plans.is_empty());
    }

    #[test]
    fn search_result_disposition_conceals_masks_and_preserves_client_param() {
        // Denied read ⇒ omit the record entirely (concealment), regardless
        // of the client's mask request.
        assert_eq!(
            search_result_disposition(None, false),
            ResultDisposition::Omit
        );
        assert_eq!(
            search_result_disposition(None, true),
            ResultDisposition::Omit
        );

        // Readable with no obligation:
        //  - flag off / no mask policy + client didn't ask ⇒ full record
        //    (pre-SEC-G3 behaviour preserved).
        assert_eq!(
            search_result_disposition(Some(&[]), false),
            ResultDisposition::Full
        );
        //  - client asked to mask ⇒ masked (the existing convenience).
        assert_eq!(
            search_result_disposition(Some(&[]), true),
            ResultDisposition::Masked
        );

        // A `mask` obligation masks even when the client did NOT ask — the
        // SEC-G3 bypass being closed (a mask-only policy can no longer be
        // defeated by omitting `mask_sensitive`).
        let mask = ["mask".to_string()];
        let field_mask = ["mask:identifiers".to_string()];
        assert_eq!(
            search_result_disposition(Some(&mask), false),
            ResultDisposition::Masked
        );
        assert_eq!(
            search_result_disposition(Some(&mask), true),
            ResultDisposition::Masked
        );
        assert_eq!(
            search_result_disposition(Some(&field_mask), false),
            ResultDisposition::Masked
        );

        // An unrelated obligation does not force masking on its own.
        let other = ["audit".to_string()];
        assert_eq!(
            search_result_disposition(Some(&other), false),
            ResultDisposition::Full
        );
    }
}

#[cfg(test)]
mod merge_transfer_tests {
    use super::merge_duplicate_into_main;
    use crate::models::{Address, Gender, HumanName, Person};

    fn person(family: &str) -> Person {
        Person::new(
            HumanName {
                use_type: None,
                family: family.into(),
                given: vec!["A".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        )
    }

    fn at(line1: &str) -> Address {
        Address {
            use_type: None,
            line1: Some(line1.into()),
            line2: None,
            city: Some("York".into()),
            state: None,
            postal_code: None,
            country: Some("GB".into()),
        }
    }

    /// An address both records hold is kept once; a new one is carried.
    #[test]
    fn a_shared_address_is_not_doubled() {
        let mut main = person("Main");
        main.addresses = vec![at("1 Shared Street")];
        let mut dup = person("Dup");
        dup.addresses = vec![at("1 Shared Street"), at("2 New Street")];
        let (merged, _) = merge_duplicate_into_main(&main, &dup);
        assert_eq!(merged.addresses.len(), 2, "{:?}", merged.addresses);
        assert!(
            merged
                .addresses
                .iter()
                .any(|a| a.line1.as_deref() == Some("2 New Street"))
        );
    }
}
