//! REST handlers for events.
//!
//! One async function per route (CRUD, search, match, dedup, merge,
//! privacy export/mask, audit) plus their request/response DTOs and a
//! few private blocking/conversion helpers. Each public handler carries
//! a `#[utoipa::path]` attribute that feeds
//! [`ApiDoc`](crate::api::rest::ApiDoc). Handlers take
//! [`AppState`] via Axum's `State` extractor
//! and return `impl IntoResponse`: bare JSON on success
//! ([`ok`]), and an RFC 9457 problem
//! ([`ApiProblem`]) on error, with an
//! appropriate [`StatusCode`].

use crate::api::{ApiProblem, ok};
use axa::cursor_pagination::{CursorLimits, CursorPage};
use axa::extract::{Json, Path, Query};
use axum::{
    extract::{OriginalUri, State},
    http::{StatusCode, header::LINK},
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::models::{Event, EventLink, EventStatus, EventType, LinkType};

use super::state::AppState;

// ---------------------------------------------------------------------------
// Health
// ---------------------------------------------------------------------------

/// Body returned by the health-check endpoint.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Liveness status string (`"healthy"`).
    pub status: String,
    /// Service name (`"event-service"`).
    pub service: String,
    /// Crate version from `CARGO_PKG_VERSION`.
    pub version: String,
}

#[utoipa::path(
    get,
    path = "/api/health",
    tag = "health",
    responses((status = 200, description = "Service is healthy", body = HealthResponse))
)]
/// Liveness probe: always returns a 200 [`HealthResponse`] naming the
/// service and version. Used by orchestrators and load balancers.
pub async fn health_check() -> impl IntoResponse {
    Json(HealthResponse {
        status: "healthy".into(),
        service: "event-service".into(),
        version: env!("CARGO_PKG_VERSION").into(),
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

// ---------------------------------------------------------------------------
// Event CRUD
// ---------------------------------------------------------------------------

/// Create-event request body: a flattened [`Event`] (the create
/// endpoint deserializes the event JSON directly).
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateEventRequest {
    /// The event to create, deserialized inline.
    #[serde(flatten)]
    pub event: Event,
}

#[utoipa::path(
    post,
    path = "/api/events",
    tag = "events",
    request_body = Event,
    responses(
        (status = 201, description = "Event created"),
        (status = 409, description = "Potential duplicates detected"),
        (status = 422, description = "Validation error"),
        (status = 500, description = "Internal server error")
    )
)]
/// `POST /events` — create one event.
///
/// Serves HTTP `POST /api/events`. The flow is: validate the body,
/// mint a `Uuid` when the payload's `id` is nil, run duplicate
/// detection via `check_duplicates_internal`, persist through the
/// repository (which also streams a `Created` event and writes an
/// audit row), index the new event for search, and return `201`.
///
/// Why this ordering: validation and duplicate detection are cheap
/// guards that run *before* the database write, so a bad or duplicate
/// request never touches persistence. The search index is updated
/// *after* a successful insert; an index failure is logged but does
/// not fail the request (the DB row is the source of truth).
///
/// # Errors
///
/// This handler returns an RFC 9457 problem ([`ApiProblem`]) (never a
/// `Result`) with one of these statuses:
///
/// - `422 Unprocessable Entity` — the body failed
///   [`validate_event`](crate::validation::validate_event); the joined
///   field errors are in the message. Chosen over `400` because the
///   JSON parsed fine but its *contents* are semantically invalid.
/// - `409 Conflict` — duplicate detection found at least one candidate
///   at/above the configured threshold; the
///   [`DuplicateCheckResponse`] is attached in `errors` so the
///   caller can review before retrying. `409` (not `422`) signals a
///   conflict with existing state rather than a malformed request.
/// - `500 Internal Server Error` — the repository `create` failed.
pub async fn create_event(
    State(state): State<AppState>,
    Json(mut payload): Json<Event>,
) -> impl IntoResponse {
    let validation_errors = crate::validation::validate_event(&payload);
    if !validation_errors.is_empty() {
        let msg = validation_errors
            .iter()
            .map(|e| format!("{}: {}", e.field, e.message))
            .collect::<Vec<_>>()
            .join("; ");
        let err = ApiProblem::new("validation", format!("Validation failed: {msg}"));
        return err.respond(StatusCode::UNPROCESSABLE_ENTITY);
    }

    if payload.id == Uuid::nil() {
        payload.id = Uuid::new_v4();
    }

    // Real-time duplicate detection: block by name + start-date day,
    // score the candidates, keep those at/above the configured
    // threshold. A non-empty result means the caller is likely
    // re-creating an existing event.
    let duplicates = check_duplicates_internal(&state, &payload).await;
    if !duplicates.is_empty() {
        let dup_response = DuplicateCheckResponse {
            has_duplicates: true,
            potential_matches: duplicates,
        };
        // Attach the scored candidates as structured `errors`
        // so the client can show them and decide whether to proceed.
        let details = serde_json::to_value(&dup_response).ok();
        let mut err = ApiProblem::new(
            "duplicate_detected",
            "Potential duplicate events found. Review matches before proceeding.",
        );
        err.errors = details;
        // 409 Conflict: the request conflicts with existing records.
        return err.respond(StatusCode::CONFLICT);
    }

    match state.event_repository.create(&payload).await {
        Ok(event) => {
            // Index after a successful insert. A search-index failure
            // is non-fatal: the DB row is authoritative, so we log and
            // still report 201 rather than rolling back the create.
            if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &event).await {
                crate::metrics::METRICS
                    .event_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to index event: {}", e);
            }
            ok(StatusCode::CREATED, event)
        }
        Err(e) => ApiProblem::new("database_error", format!("Failed to create event: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[utoipa::path(
    get,
    path = "/api/events/{id}",
    tag = "events",
    params(("id" = Uuid, Path, description = "Event UUID")),
    responses(
        (status = 200, description = "Event found"),
        (status = 404, description = "Event not found")
    )
)]
/// `GET /events/{id}` — fetch one non-deleted event by `id`.
///
/// Serves HTTP `GET /api/events/{id}`. Returns the event as bare JSON
/// on a hit.
///
/// # Errors
///
/// - `404 Not Found` — no active event has that `id` (the repository
///   returned `Ok(None)`); chosen so soft-deleted rows read as absent.
/// - `500 Internal Server Error` — the repository lookup failed.
pub async fn get_event(State(state): State<AppState>, Path(id): Path<Uuid>) -> impl IntoResponse {
    match state.event_repository.get_by_id(&id).await {
        Ok(Some(event)) => ok(StatusCode::OK, event),
        Ok(None) => ApiProblem::new("not_found", format!("Event with id '{id}' not found"))
            .respond(StatusCode::NOT_FOUND),
        Err(e) => ApiProblem::new("database_error", format!("Failed to retrieve event: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[utoipa::path(
    put,
    path = "/api/events/{id}",
    tag = "events",
    params(("id" = Uuid, Path, description = "Event UUID")),
    request_body = Event,
    responses(
        (status = 200, description = "Event updated"),
        (status = 404, description = "No such event, or it is deleted"),
        (status = 422, description = "Validation error")
    )
)]
/// `PUT /events/{id}` — replace one event.
///
/// Serves HTTP `PUT /api/events/{id}`. Validates the body, forces
/// the payload's `id` to the path `id` (the path is authoritative, so
/// a mismatched body id cannot retarget the write), replaces the event
/// and its child rows through the repository, re-indexes for search,
/// and returns `200`. Unlike create, update does *not* run duplicate
/// detection — the caller is editing a known record.
///
/// # Errors
///
/// - `422 Unprocessable Entity` — the body failed
///   [`validate_event`](crate::validation::validate_event).
/// - `500 Internal Server Error` — the repository `update` failed.
///
/// A search-index failure after a successful update is logged, not
/// surfaced, for the same source-of-truth reason as create.
pub async fn update_event(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(mut payload): Json<Event>,
) -> impl IntoResponse {
    let validation_errors = crate::validation::validate_event(&payload);
    if !validation_errors.is_empty() {
        let msg = validation_errors
            .iter()
            .map(|e| format!("{}: {}", e.field, e.message))
            .collect::<Vec<_>>()
            .join("; ");
        let err = ApiProblem::new("validation", format!("Validation failed: {msg}"));
        return err.respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    payload.id = id;
    match state.event_repository.update(&payload).await {
        Ok(event) => {
            if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &event).await {
                crate::metrics::METRICS
                    .event_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to update event in search index: {}", e);
            }
            ok(StatusCode::OK, event)
        }
        Err(crate::Error::EventNotFound(_)) => {
            ApiProblem::new("not_found", "Event not found").respond(StatusCode::NOT_FOUND)
        }
        Err(e) => ApiProblem::new("database_error", format!("Failed to update event: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[utoipa::path(
    delete,
    path = "/api/events/{id}",
    tag = "events",
    params(("id" = Uuid, Path, description = "Event UUID")),
    responses(
        (status = 204, description = "Event deleted"),
        (status = 404, description = "No such event, or already deleted"),
        (status = 500, description = "Internal server error")
    )
)]
/// `DELETE /events/{id}` — soft-delete one event.
///
/// Serves HTTP `DELETE /api/events/{id}`. Marks the event inactive
/// (soft delete — the row is retained for the audit trail) and removes
/// it from the search index, then returns `204 No Content`.
///
/// # Errors
///
/// - `404 Not Found` — no such event, or it is already deleted. A second
///   delete used to answer `204` and re-stamp `deleted_at`, losing when the
///   event was really deleted, and publish another `Deleted` event; the
///   FHIR and gRPC deletes already answered not-found (SEC-B12).
/// - `500 Internal Server Error` — the repository `delete` failed.
///
/// A search-index removal failure is logged, not surfaced.
pub async fn delete_event(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    match state.event_repository.delete(&id).await {
        Ok(()) => {
            if let Err(e) =
                crate::search::delete_off_runtime(&state.search_engine, &id.to_string()).await
            {
                crate::metrics::METRICS
                    .event_search_index_failures_total
                    .inc();
                tracing::warn!("Failed to delete event from search index: {}", e);
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(crate::Error::EventNotFound(_)) => {
            ApiProblem::new("not_found", "Event not found").respond(StatusCode::NOT_FOUND)
        }
        Err(e) => ApiProblem::new("database_error", format!("Failed to delete event: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

/// Query-string parameters for `GET /events/search`.
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct SearchQuery {
    /// Free-text query (name / description / keywords / parties / identifiers).
    pub q: String,
    /// Page size (default 10, at most 500; anything else is a `422`). Read
    /// from the URI by [`CursorPage::new`], declared here for `OpenAPI`.
    #[param(value_type = Option<u64>)]
    #[serde(default)]
    pub limit: Option<String>,
    /// From the previous page's `Link: rel="next"`. Read from the URI by
    /// [`CursorPage::new`].
    #[serde(default)]
    pub cursor: Option<String>,
    /// Use fuzzy title search instead of exact full-text search.
    #[serde(default)]
    pub fuzzy: bool,
    /// Mask sensitive PII (party emails, etc.) before returning.
    #[serde(default)]
    pub mask_sensitive: bool,
    /// Optional ISO date (yyyy-mm-dd) start-date filter range — start.
    pub date_from: Option<String>,
    /// Optional ISO date (yyyy-mm-dd) start-date filter range — end (inclusive).
    pub date_to: Option<String>,
    /// Optional event status filter.
    pub event_status: Option<EventStatus>,
    /// Optional event type filter.
    pub event_type: Option<EventType>,
}

/// Page sizes of `GET /api/events/search`.
const SEARCH_LIMITS: CursorLimits = CursorLimits {
    default_limit: 10,
    max_limit: 500,
};

/// Page sizes of `GET /api/events`: a larger `limit` is refused, not clamped.
const LIST_LIMITS: CursorLimits = CursorLimits {
    default_limit: 50,
    max_limit: 500,
};

/// The longest `keyword` filter, the stored per-keyword cap (SEC-M1).
const MAX_KEYWORD_LEN: usize = 512;

/// Query-string parameters for `GET /events`, besides `limit` and `cursor`.
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct ListQuery {
    /// Only events carrying exactly this keyword.
    pub keyword: Option<String>,
    /// Mask sensitive PII (party emails, etc.) before returning.
    #[serde(default)]
    pub mask_sensitive: bool,
}

#[utoipa::path(
    get,
    path = "/api/events",
    tag = "events",
    params(
        ListQuery,
        ("limit" = Option<u64>, Query, description = "Page size, default 50, at most 500"),
        ("cursor" = Option<String>, Query, description = "From the previous page's Link header")
    ),
    responses(
        (status = 200, description = "Events, latest start_date first", body = Vec<Event>),
        (status = 422, description = "Invalid limit, cursor or keyword"),
        (status = 500, description = "Internal server error")
    )
)]
/// `GET /events` — active events, latest `start_date` first, optionally only
/// those carrying one keyword.
///
/// Unlike search this order does not depend on relevance, so a reader that
/// stops early holds the newest events. Pages by signed cursor
/// (`agents/share/restful.md`): `Link: rel="next"` while rows follow.
pub async fn list_events(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<ListQuery>,
) -> impl IntoResponse {
    let page = match CursorPage::new(crate::cursor_key::key(), LIST_LIMITS, &uri) {
        Ok(page) => page,
        Err(refused) => {
            return ApiProblem::new("invalid_page", refused.to_string()).respond(refused.status());
        }
    };
    if params
        .keyword
        .as_deref()
        .is_some_and(|keyword| keyword.len() > MAX_KEYWORD_LEN)
    {
        return ApiProblem::new("validation", "keyword is too long")
            .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    // A failed read is an error, never a short page: the caller would take
    // the missing events not to exist.
    let failed = |error: crate::Error| {
        ApiProblem::new("internal_error", error.to_string())
            .respond(StatusCode::INTERNAL_SERVER_ERROR)
    };
    let ids = match state
        .event_repository
        .list_newest_ids(params.keyword.as_deref(), page.limit() + 1, page.offset())
        .await
    {
        Ok(ids) => ids,
        Err(error) => return failed(error),
    };
    let (ids, more) = page.split(ids);
    let mut events = Vec::with_capacity(ids.len());
    for id in ids {
        match state.event_repository.get_by_id(&id).await {
            Ok(Some(event)) if params.mask_sensitive => {
                events.push(crate::privacy::mask_event(&event));
            }
            Ok(Some(event)) => events.push(event),
            // Deleted since the ids were read.
            Ok(None) => {}
            Err(error) => return failed(error),
        }
    }
    let mut response = ok(StatusCode::OK, events);
    if more && let Some(link) = page.next_link() {
        response.headers_mut().insert(LINK, link);
    }
    response
}

/// Paginated search results envelope.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResponse {
    /// The matching events on this page (post-filter, post-mask).
    pub events: Vec<Event>,
    /// Number of events on this page.
    pub total: usize,
    /// Whether the index holds hits after this page. A short page does not
    /// mean the end: post-filters and deleted rows shorten pages.
    pub has_more: bool,
    /// Echo of the original query string.
    pub query: String,
    /// The effective page size.
    pub limit: u64,
}

#[utoipa::path(
    get,
    path = "/api/events/search",
    tag = "search",
    params(SearchQuery),
    responses(
        (status = 200, description = "Search results; `Link: rel=\"next\"` while hits follow", body = SearchResponse),
        (status = 422, description = "Invalid limit or cursor"),
        (status = 500, description = "Search error")
    )
)]
/// `GET /events/search` — full-text / fuzzy search over events.
///
/// Serves HTTP `GET /api/events/search`. Runs a full-text or (when
/// `fuzzy`) a fuzzy title search against the Tantivy index, takes the
/// page the signed cursor names, hydrates each hit id from the repository,
/// then applies the optional post-filters in `params`:
/// `event_status`, `event_type`, and the `date_from` / `date_to`
/// `start_date` bounds (compared as `yyyy-mm-dd` strings). When
/// `mask_sensitive` is set, each surviving event is passed through
/// [`mask_event`](crate::privacy::mask_event) so party emails and
/// identifier values are redacted before serialization.
///
/// Filtering happens after hydration (not in the index query) because
/// the status/type/date predicates are applied against the
/// authoritative DB records, not the index's denormalized copy. Whether
/// more follow is decided from the index hits, so a page the filters
/// shorten does not end the walk.
///
/// # Errors
///
/// - `422 Unprocessable Entity` — a `limit` of zero or above 500, or a
///   cursor this service did not sign for this search.
/// - `500 Internal Server Error` — the search-engine query failed.
///   (Individual unpar-seable hit ids and repository misses are skipped
///   silently rather than failing the whole request.)
pub async fn search_events(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(params): Query<SearchQuery>,
) -> impl IntoResponse {
    // Observed when it drops, on every way out.
    let _timer = crate::metrics::METRICS
        .event_search_duration_seconds
        .start_timer();
    let page = match CursorPage::new(crate::cursor_key::key(), SEARCH_LIMITS, &uri) {
        Ok(page) => page,
        Err(refused) => {
            return ApiProblem::new("invalid_page", refused.to_string()).respond(refused.status());
        }
    };
    let offset = usize::try_from(page.offset()).unwrap_or(usize::MAX);
    let limit = usize::try_from(page.limit()).unwrap_or(usize::MAX);
    // One hit beyond the page says whether more follow.
    let total_needed = offset.saturating_add(limit).saturating_add(1);

    let event_ids = if params.fuzzy {
        state.search_engine.fuzzy_search(&params.q, total_needed)
    } else {
        state.search_engine.search(&params.q, total_needed)
    };

    let ids = match event_ids {
        Ok(ids) => ids,
        Err(e) => {
            let err = ApiProblem::new("search_error", format!("Search failed: {e}"));
            return err.respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

    let window: Vec<_> = ids
        .into_iter()
        .skip(offset)
        .take(limit.saturating_add(1))
        .collect();
    let (paginated, has_more) = page.split(window);
    let mut events = Vec::new();
    for id_str in paginated {
        let Ok(id) = Uuid::parse_str(&id_str) else {
            continue;
        };
        if let Ok(Some(event)) = state.event_repository.get_by_id(&id).await {
            if let Some(ref s) = params.event_status
                && event.event_status != *s
            {
                continue;
            }
            if let Some(ref t) = params.event_type
                && event.event_type != *t
            {
                continue;
            }
            // Date bounds compare ISO `yyyy-mm-dd` strings, which sort
            // lexicographically the same as chronologically; keeps only
            // events whose start-date day is within [date_from, date_to].
            if let Some(from) = params.date_from.as_deref()
                && event.start_date.format("%Y-%m-%d").to_string().as_str() < from
            {
                continue;
            }
            if let Some(to) = params.date_to.as_deref()
                && event.start_date.format("%Y-%m-%d").to_string().as_str() > to
            {
                continue;
            }
            // Redact PII (party emails, identifier values) on request,
            // e.g. for lower-trust consumers of the search surface.
            if params.mask_sensitive {
                events.push(crate::privacy::mask_event(&event));
            } else {
                events.push(event);
            }
        }
    }

    let response = SearchResponse {
        total: events.len(),
        has_more,
        events,
        query: params.q,
        limit: page.limit(),
    };
    let mut response = ok(StatusCode::OK, response);
    if has_more && let Some(link) = page.next_link() {
        response.headers_mut().insert(LINK, link);
    }
    response
}

// ---------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------

/// Request body for `POST /events/match`: the probe event (flattened)
/// plus optional score threshold and result limit.
#[derive(Debug, Deserialize, ToSchema)]
pub struct MatchRequest {
    /// The event to find matches for, deserialized inline.
    #[serde(flatten)]
    pub event: Event,
    /// Minimum score to include in results (defaults to 0.5).
    #[serde(default)]
    pub threshold: Option<f64>,
    /// Max number of matches to return (defaults to 10).
    #[serde(default = "default_match_limit")]
    pub limit: usize,
}

/// Default `limit` for the match endpoint when unspecified.
fn default_match_limit() -> usize {
    10
}

/// One scored candidate returned by match / dedup endpoints.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MatchResponse {
    /// The candidate event.
    pub event: Event,
    /// Overall match score in `[0.0, 1.0]`, from the `event-matcher`
    /// crate: renormalised over the components both events hold.
    pub score: f64,
    /// Whether the matcher counts the pair as a match (score at or above
    /// the configured threshold).
    #[serde(default)]
    pub is_match: bool,
    /// Human label for the matcher's confidence band (`certain` ≥ 0.90,
    /// `probable` ≥ 0.75, else `possible`).
    pub quality: String,
    /// Which strategy produced the score (`"probabilistic"`).
    pub detection_method: String,
    /// Optional per-component score breakdown as JSON, shaped as
    /// [`MatchScoreBreakdown`](crate::matching::MatchScoreBreakdown): a
    /// component either event lacks is `null`.
    pub score_breakdown: Option<serde_json::Value>,
    /// How much the compared data proves (`agents/share/match-evidence.md`):
    /// component names and bits only, never field values.
    #[serde(default)]
    pub evidence: crate::matching::MatchEvidence,
}

/// Collection wrapper for match results.
#[derive(Debug, Serialize, ToSchema)]
pub struct MatchResultsResponse {
    /// The scored matches, best first.
    pub matches: Vec<MatchResponse>,
    /// Number of matches returned.
    pub total: usize,
}

#[utoipa::path(
    post,
    path = "/api/events/match",
    tag = "matching",
    request_body = MatchRequest,
    responses((status = 200, description = "Match results", body = MatchResultsResponse))
)]
/// `POST /events/match` — find candidate matches for a probe event.
///
/// Serves HTTP `POST /api/events/match`. Gathers blocking candidates
/// via `blocking_candidates` (search index hits sharing a similar
/// name on the same `start_date` day), scores each against the probe
/// with the configured matcher, drops anything below `threshold`
/// (default `0.5`), and returns the top `limit` as a
/// [`MatchResultsResponse`].
///
/// The name + date blocking keeps scoring to a small candidate set
/// instead of the whole table: events that don't share a day and a
/// roughly similar name are extremely unlikely to be the same event,
/// so they're never scored.
///
/// # Errors
///
/// - `500 Internal Server Error` — the matcher `find_matches` call
///   failed.
pub async fn match_event(
    State(state): State<AppState>,
    Json(payload): Json<MatchRequest>,
) -> impl IntoResponse {
    let candidates = blocking_candidates(&state, &payload.event).await;
    let frequencies = state.frequencies.current();

    let match_results =
        match state
            .matcher
            .find_matches(&payload.event, &candidates, frequencies.as_ref())
        {
            Ok(r) => r,
            Err(e) => {
                let err = ApiProblem::new("match_error", format!("Matching failed: {e}"));
                return err.respond(StatusCode::INTERNAL_SERVER_ERROR);
            }
        };

    crate::metrics::METRICS.record_match(match_results.iter().map(|m| m.score));
    let threshold = payload.threshold.unwrap_or(0.5);
    let matches: Vec<MatchResponse> = match_results
        .into_iter()
        .filter(|m| m.score >= threshold)
        .take(payload.limit.min(NAME_BLOCK))
        .map(to_match_response)
        .collect();

    let response = MatchResultsResponse {
        total: matches.len(),
        matches,
    };
    ok(StatusCode::OK, response)
}

// ---------------------------------------------------------------------------
// Duplicate detection
// ---------------------------------------------------------------------------

/// Result of a duplicate check: whether any candidates crossed the
/// configured threshold, and the matches themselves.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DuplicateCheckResponse {
    /// `true` when at least one candidate scored at/above threshold.
    pub has_duplicates: bool,
    /// The scored potential duplicates.
    pub potential_matches: Vec<MatchResponse>,
}

/// Shared duplicate-detection core used by `create_event`,
/// `check_duplicates`, and (PRO-H11) the gRPC `CreateEvent` RPC: block
/// by name + date, score through the `event-matcher` crate with the
/// cached value frequencies, keep the matcher's matches (score at or
/// above the configured `threshold_score`) and the pairs whose evidence is
/// `proven` whatever their score, each with its evidence.
pub(crate) async fn check_duplicates_internal(
    state: &AppState,
    event: &Event,
) -> Vec<MatchResponse> {
    let candidates = blocking_candidates(state, event).await;
    let frequencies = state.frequencies.current();
    state
        .matcher
        .find_matches(event, &candidates, frequencies.as_ref())
        .map_or_else(
            |_| Vec::new(),
            |mut results| {
                // Proven pairs come first so the cap cannot drop one; each
                // group stays best-first.
                results.sort_by_key(|m| !m.evidence.is_proven());
                results
                    .into_iter()
                    .filter(|m| m.is_match || m.evidence.is_proven())
                    .take(NAME_BLOCK)
                    .map(to_match_response)
                    .collect()
            },
        )
}

/// Index hits scored per probe before namesakes are added.
const NAME_BLOCK: usize = 100;

/// Most namesakes scored beyond the name search.
const SAME_NAME_MAX: i64 = 1_000;

/// Build the candidate set for matching ("blocking").
///
/// Queries the search index for events with a similar name on the same
/// `start_date` day, hydrates them from the repository, and excludes
/// the probe event's own `id`. This name + date blocking is the key
/// scalability lever: it bounds the number of full record loads and
/// pairwise scores to a small, plausible set rather than the entire
/// event table. Up to 100 index hits are considered; when there are that many, every
/// event with exactly this name is too (up to 1,000, nearest in time first).
async fn blocking_candidates(state: &AppState, event: &Event) -> Vec<Event> {
    // Block on the calendar day of the start date (yyyy-mm-dd); the
    // matcher's time component still scores sub-day proximity.
    let date = event.start_date.format("%Y-%m-%d").to_string();
    let hits = state
        .search_engine
        .search_by_name_and_date(&event.name, Some(&date), NAME_BLOCK)
        .unwrap_or_default();
    let full = hits.len() >= NAME_BLOCK;
    let mut ids: Vec<Uuid> = hits
        .iter()
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect();
    // A full block may have left some out, so score the namesakes too.
    if full {
        match state
            .event_repository
            .ids_with_name(&event.name, event.start_date, SAME_NAME_MAX)
            .await
        {
            Ok(same) => {
                if same.len() >= usize::try_from(SAME_NAME_MAX).unwrap_or(usize::MAX) {
                    tracing::warn!(
                        limit = SAME_NAME_MAX,
                        "more namesakes than are compared; a duplicate may be missed"
                    );
                }
                let seen: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
                ids.extend(same.into_iter().filter(|id| !seen.contains(id)));
            }
            Err(error) => tracing::warn!(%error, "namesake lookup failed"),
        }
    }
    add_identifier_candidates(state, event, &mut ids).await;
    let mut candidates = Vec::new();
    for id in ids {
        if id == event.id {
            continue;
        }
        if let Ok(Some(e)) = state.event_repository.get_by_id(&id).await {
            candidates.push(e);
        }
    }
    candidates
}

/// Add every event sharing an identifier value with `event`: a rescheduled
/// or retitled listing is not found by name and date.
async fn add_identifier_candidates(state: &AppState, event: &Event, ids: &mut Vec<Uuid>) {
    let values: Vec<String> = event
        .identifiers
        .iter()
        .map(|id| id.value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    if values.is_empty() {
        return;
    }
    match state
        .event_repository
        .ids_sharing_identifier(&values, SAME_NAME_MAX)
        .await
    {
        Ok(shared) => {
            let seen: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
            ids.extend(shared.into_iter().filter(|id| !seen.contains(id)));
        }
        Err(error) => tracing::warn!(%error, "identifier lookup failed"),
    }
}

/// Convert an internal [`MatchResult`](crate::matching::MatchResult)
/// into the API [`MatchResponse`]: the matcher's score, verdict, quality
/// band and evidence, and the breakdown as JSON.
fn to_match_response(m: crate::matching::MatchResult) -> MatchResponse {
    let quality = m.quality();
    let breakdown_json = serde_json::to_value(&m.breakdown).ok();
    MatchResponse {
        event: m.event,
        score: m.score,
        is_match: m.is_match,
        quality: quality.into(),
        detection_method: "probabilistic".into(),
        score_breakdown: breakdown_json,
        evidence: m.evidence,
    }
}

#[utoipa::path(
    post,
    path = "/api/events/check-duplicates",
    tag = "deduplication",
    request_body = Event,
    responses((status = 200, description = "Duplicate check result", body = DuplicateCheckResponse))
)]
/// `POST /events/check-duplicates` — explicit duplicate check.
///
/// Serves HTTP `POST /api/events/check-duplicates`. Runs the same
/// name + date blocking + scoring as `create_event` (via
/// `check_duplicates_internal`) but *without* persisting anything,
/// so a client can pre-flight a create. Always returns `200` with a
/// [`DuplicateCheckResponse`]; an empty `potential_matches` with
/// `has_duplicates = false` means the create would not conflict.
pub async fn check_duplicates(
    State(state): State<AppState>,
    Json(event): Json<Event>,
) -> impl IntoResponse {
    let matches = check_duplicates_internal(&state, &event).await;
    let response = DuplicateCheckResponse {
        has_duplicates: !matches.is_empty(),
        potential_matches: matches,
    };
    ok(StatusCode::OK, response)
}

// ---------------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------------

/// Build the survivor event by unioning `duplicate`'s data into a clone
/// of `main`, returning the merged event plus a `transferred` snapshot
/// map of the data carried over.
///
/// De-duplicates identifiers by `(value, identifier_type)`; locations,
/// parties (organizers / performers / attendees), `same_as`,
/// `alternate_names`, and `keywords` by value equality. Records the
/// duplicate's primary name as an alternate name and adds a `Replaces`
/// link main → duplicate.
fn merge_event_data(
    main: &Event,
    duplicate: &Event,
) -> (Event, serde_json::Map<String, serde_json::Value>) {
    let mut merged = main.clone();
    let mut transferred = serde_json::Map::new();

    // Identifiers: add ones not already present.
    for id in &duplicate.identifiers {
        let dup = merged
            .identifiers
            .iter()
            .any(|x| x.value == id.value && x.identifier_type == id.identifier_type);
        if !dup {
            merged.identifiers.push(id.clone());
            transferred
                .entry("identifiers".to_string())
                .or_insert_with(|| serde_json::Value::Array(vec![]))
                .as_array_mut()
                .unwrap()
                .push(serde_json::to_value(id).unwrap_or_default());
        }
    }

    // The duplicate's name becomes an alternate name on the main.
    if !merged.alternate_names.contains(&duplicate.name) {
        merged.alternate_names.push(duplicate.name.clone());
    }

    // Union of alternate_names.
    for n in &duplicate.alternate_names {
        if !merged.alternate_names.contains(n) {
            merged.alternate_names.push(n.clone());
        }
    }

    // Union of keywords.
    for k in &duplicate.keywords {
        if !merged.keywords.contains(k) {
            merged.keywords.push(k.clone());
        }
    }

    // Append locations, parties, offers, same_as where not already
    // present. Each `Location` is a variant union (Place / address /
    // virtual / text) and each `Party` carries no own id, so both are
    // de-duplicated by full structural equality (`l == loc`).
    for loc in &duplicate.location {
        if !merged.location.iter().any(|l| l == loc) {
            merged.location.push(loc.clone());
        }
    }
    for p in &duplicate.organizers {
        if !merged.organizers.iter().any(|x| x == p) {
            merged.organizers.push(p.clone());
        }
    }
    for p in &duplicate.performers {
        if !merged.performers.iter().any(|x| x == p) {
            merged.performers.push(p.clone());
        }
    }
    for p in &duplicate.attendees {
        if !merged.attendees.iter().any(|x| x == p) {
            merged.attendees.push(p.clone());
        }
    }
    for s in &duplicate.same_as {
        if !merged.same_as.contains(s) {
            merged.same_as.push(s.clone());
        }
    }

    // Link main → replaces duplicate.
    merged.links.push(EventLink {
        other_event_id: duplicate.id,
        link_type: LinkType::Replaces,
    });

    (merged, transferred)
}

/// Why `merge_by_id` did not merge.
#[derive(Debug)]
pub(crate) enum MergeRefused {
    /// `main` and `duplicate` are the same id (SEC-B5).
    SameRecord,
    /// No active event has the `main` id.
    MainMissing(Uuid),
    /// No active event has the `duplicate` id.
    DuplicateMissing(Uuid),
    /// A concurrent merge or delete won the row lock first (SEC-B5), or the
    /// locked pair may no longer be merged automatically.
    Conflict(String),
    /// A repository fetch or the merge transaction failed.
    Database(String),
}

impl MergeRefused {
    /// The HTTP answer `POST /api/events/merge` gives for this refusal.
    fn respond(self) -> axum::response::Response {
        match self {
            Self::SameRecord => ApiProblem::new(
                "invalid_merge",
                "main_event_id and duplicate_event_id must differ".to_string(),
            )
            .respond(StatusCode::UNPROCESSABLE_ENTITY),
            Self::MainMissing(id) => {
                ApiProblem::new("not_found", format!("Main event {id} not found"))
                    .respond(StatusCode::NOT_FOUND)
            }
            Self::DuplicateMissing(id) => {
                ApiProblem::new("not_found", format!("Duplicate event {id} not found"))
                    .respond(StatusCode::NOT_FOUND)
            }
            Self::Conflict(why) => {
                ApiProblem::new("merge_conflict", why).respond(StatusCode::CONFLICT)
            }
            Self::Database(why) => {
                ApiProblem::new("database_error", why).respond(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }
}

/// Whether the duplicate (second) may be merged into the survivor (first),
/// both as read under the merge's row locks.
type MayMerge<'a> = dyn Fn(&Event, &Event) -> bool + Send + Sync + 'a;

/// Merge the event `duplicate_id` into the event `main_id`: the one merge
/// path, used by `POST /api/events/merge` and by the batch scan's
/// automatic merge (spec §13 T-15), so both take the same row locks, the
/// same self-merge refusal, the same audit and outbox rows and the same
/// search-index updates.
///
/// The repository reads both events itself, under the merge's row locks, so
/// a survivor that already absorbed one duplicate in this scan keeps what it
/// absorbed and an edit committed meanwhile is not overwritten (UPD-3). The
/// reads here only name the missing event in a `404`.
///
/// `may_merge` decides on those locked reads: when it says no, nothing is
/// written and the answer is [`MergeRefused::Conflict`].
pub(crate) async fn merge_by_id(
    state: &AppState,
    main_id: Uuid,
    duplicate_id: Uuid,
    may_merge: &MayMerge<'_>,
) -> Result<crate::db::MergeOutcome, MergeRefused> {
    // SEC-B5: a record cannot be merged into itself. With `main ==
    // duplicate` the merge applies the survivor and then soft-deletes the
    // same id, so the record is gone. Refused before any read, as person,
    // course and the controller-style services already do.
    if main_id == duplicate_id {
        return Err(MergeRefused::SameRecord);
    }
    match state.event_repository.get_by_id(&main_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return Err(MergeRefused::MainMissing(main_id)),
        Err(e) => {
            return Err(MergeRefused::Database(format!(
                "Failed to fetch main event: {e}"
            )));
        }
    }
    match state.event_repository.get_by_id(&duplicate_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return Err(MergeRefused::DuplicateMissing(duplicate_id)),
        Err(e) => {
            return Err(MergeRefused::Database(format!(
                "Failed to fetch duplicate event: {e}"
            )));
        }
    }

    let fold = |main: &Event, duplicate: &Event| {
        if may_merge(main, duplicate) {
            Ok(merge_event_data(main, duplicate))
        } else {
            Err(crate::Error::Conflict(
                "the pair changed and is no longer proven".into(),
            ))
        }
    };

    // Persist the survivor's updates and soft-delete the duplicate
    // atomically in one transaction; the repository enqueues the `Merged`
    // (+`merged_from`) and `Deleted` outbox rows and publishes the
    // in-memory `Merged`/`Deleted` stream events.
    let done = match state
        .event_repository
        .merge(&main_id, &duplicate_id, &fold)
        .await
    {
        Ok(done) => done,
        Err(crate::Error::Conflict(why)) => return Err(MergeRefused::Conflict(why)),
        Err(e) => {
            return Err(MergeRefused::Database(format!(
                "Failed to merge events: {e}"
            )));
        }
    };

    // Post-merge search-index updates are best-effort: the merge is
    // already committed, so failures here are logged but do not fail it.
    if let Err(e) =
        crate::search::delete_off_runtime(&state.search_engine, &duplicate_id.to_string()).await
    {
        crate::metrics::METRICS
            .event_search_index_failures_total
            .inc();
        tracing::warn!("Failed to remove duplicate from search index: {}", e);
    }
    if let Err(e) = crate::search::index_off_runtime(&state.search_engine, &done.survivor).await {
        crate::metrics::METRICS
            .event_search_index_failures_total
            .inc();
        tracing::warn!("Failed to update search index for merged event: {}", e);
    }
    Ok(done)
}

#[utoipa::path(
    post,
    path = "/api/events/merge",
    tag = "deduplication",
    request_body = crate::models::MergeRequest,
    responses(
        (status = 200, description = "Merge completed", body = crate::models::MergeResponse),
        (status = 404, description = "Event not found"),
        (status = 409, description = "Either event was merged or deleted meanwhile")
    )
)]
/// `POST /events/merge` — merge a duplicate event into a surviving one.
///
/// Serves HTTP `POST /api/events/merge`. Loads both the `main` and
/// `duplicate` events, then unions the duplicate's data onto main:
/// identifiers, alternate names, keywords, `Location` entries
/// (each `Location` variant compared by value equality), `Party`
/// entries (organizers / performers / attendees, compared by value),
/// and `same_as` URLs — appending only items not already present. The
/// duplicate's primary name is recorded as an alternate name, a
/// `Replaces` link is added main → duplicate, the duplicate is
/// soft-deleted, both search-index entries are updated, a `Merged`
/// event is published, and a [`MergeRecord`](crate::models::MergeRecord)
/// with a snapshot of transferred data is returned.
///
/// Why value-equality unions: locations, parties and offers have no
/// stable id of their own, so de-duplication is by structural equality
/// to avoid piling up byte-identical copies on the survivor.
///
/// # Errors
///
/// - `404 Not Found` — either the `main` or the `duplicate` id has no
///   active event.
/// - `409 Conflict` — either event was merged or deleted meanwhile; nothing
///   was written.
/// - `500 Internal Server Error` — a repository fetch or the atomic
///   `merge` (survivor update + duplicate soft-delete) failed.
///
/// The `merge` is transactional (survivor update + duplicate soft-delete
/// + outbox rows commit together). The search-index updates afterwards
/// are best-effort: failures there are logged but do not change the
/// `200` result.
///
/// # Panics
///
/// The `transferred` map building uses `.as_array_mut().unwrap()` and
/// `serde_json::to_value(...).unwrap_or_default()`; the `unwrap` is on
/// an entry just inserted as a JSON array, so it cannot panic in
/// practice.
pub async fn merge_events(
    State(state): State<AppState>,
    Json(req): Json<crate::models::MergeRequest>,
) -> impl IntoResponse {
    // An operator's request is not gated on evidence.
    let done = match merge_by_id(
        &state,
        req.main_event_id,
        req.duplicate_event_id,
        &|_, _| true,
    )
    .await
    {
        Ok(done) => done,
        Err(refused) => return refused.respond(),
    };

    let merge_record = crate::models::MergeRecord {
        id: Uuid::new_v4(),
        main_event_id: done.survivor.id,
        duplicate_event_id: done.duplicate.id,
        status: crate::models::MergeStatus::Completed,
        merged_by: req.merged_by,
        merge_reason: req.merge_reason,
        match_score: None,
        transferred_data: Some(serde_json::Value::Object(done.transferred)),
        merged_at: chrono::Utc::now(),
    };

    let response = crate::models::MergeResponse {
        merge_record,
        main_event: done.survivor,
    };
    ok(StatusCode::OK, response)
}

// ---------------------------------------------------------------------------
// Batch deduplication
// ---------------------------------------------------------------------------

/// Most records one batch-deduplicate request takes as probes.
const DEDUPLICATE_PAGE_MAX: usize = 1_000;

#[utoipa::path(
    post,
    path = "/api/events/deduplicate",
    tag = "deduplication",
    request_body = crate::models::BatchDeduplicationRequest,
    responses((status = 200, description = "Deduplication results", body = crate::models::BatchDeduplicationResponse))
)]
/// `POST /events/deduplicate` — batch duplicate scan.
///
/// Serves HTTP `POST /api/events/deduplicate`. Lists up to 1000
/// active events and scores each against the up-to-`max_candidates`
/// events that follow it (an upper-triangular pairwise sweep, so each
/// unordered pair is considered once). A `seen` set keyed on the
/// id pair sorted low→high additionally guards against emitting a pair
/// twice. Pairs scoring at/above `threshold` are stored in the
/// `review_queue` table (spec §13 T-15) with the matcher's evidence, and
/// the response carries the stored rows, whose ids are stable across
/// scans. A new pair is stored `pending`; a pair already stored keeps its
/// status, so a person's decision is never overridden. A still-`pending`
/// pair whose score also clears `auto_merge_threshold` **and** whose
/// evidence is `Proven`
/// ([`permits_auto_merge`](crate::matching::permits_auto_merge),
/// `agents/share/match-evidence.md` §4) is merged through
/// `merge_by_id`, the same path as `POST /api/events/merge`, into the
/// older event (earlier `created_at`, then the lower id), and its row
/// becomes `automerged`. A merge that fails leaves its row `pending` and
/// is counted in `auto_merge_failed`; the scan carries on. Value frequencies are counted from the
/// events the scan loaded (none below
/// [`MIN_FREQUENCY_POPULATION`](crate::matching::MIN_FREQUENCY_POPULATION)).
/// Always returns `200` with a `BatchDeduplicationResponse` summary.
///
/// Unlike the real-time path this does not use name + date blocking —
/// it is an explicit, bounded full scan, so the 1000-row cap and the
/// per-row `max_candidates` cap keep it tractable.
#[allow(clippy::too_many_lines)] // linear scan, persist, report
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
        match state.event_repository.row_exists(&after).await {
            Ok(true) => {}
            Ok(false) => {
                return ApiProblem::new("validation", "after names no event")
                    .respond(StatusCode::UNPROCESSABLE_ENTITY);
            }
            Err(e) => {
                return ApiProblem::new("database_error", format!("Failed to list events: {e}"))
                    .respond(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    }
    // One more than the scan takes, to tell whether any are left.
    let take = u64::try_from(limit).unwrap_or(u64::MAX);
    let mut events = match state
        .event_repository
        .list_active_after(req.after, take + 1)
        .await
    {
        Ok(p) => p,
        Err(e) => {
            return ApiProblem::new("database_error", format!("Failed to list events: {e}"))
                .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let more = events.len() > limit;
    events.truncate(limit);
    let next_after = if more {
        events.last().map(|record| record.id)
    } else {
        None
    };
    let all_records_scanned = req.after.is_none() && !more;
    let events_scanned = events.len();
    let all_pairs_compared =
        all_records_scanned && req.max_candidates.saturating_add(1) >= events_scanned;
    let frequencies = crate::matching::FrequencySource::from_events(&events);
    // Unless every pair is scored anyway, also score each probe against its
    // blocked candidates, wherever they are (as `check-duplicates` does).
    let mut blocked: Vec<Vec<usize>> = vec![Vec::new(); events_scanned];
    if !all_pairs_compared {
        // Where each record was loaded to.
        let mut at: std::collections::HashMap<Uuid, usize> =
            events.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        for (i, found) in blocked.iter_mut().enumerate() {
            for record in blocking_candidates(&state, &events[i]).await {
                let j = *at.entry(record.id).or_insert_with(|| {
                    events.push(record);
                    events.len() - 1
                });
                if j != i {
                    found.push(j);
                }
            }
            tokio::task::yield_now().await;
        }
    }
    let created_at: std::collections::HashMap<Uuid, chrono::DateTime<chrono::Utc>> =
        events.iter().map(|e| (e.id, e.created_at)).collect();
    // Each candidate pair, and whether the gate lets it merge itself.
    let mut found: Vec<(crate::db::review_queue::NewReviewItem, bool)> = Vec::new();
    // Auto-merge only on proof: a high score with `consistent` or
    // `contradicted` evidence is a pair for a person to look at. A pair
    // queued only because its evidence is proven is below `threshold`, and
    // is never merged whatever `auto_merge_threshold` says.
    let may_auto_merge = |m: &crate::matching::MatchResult| {
        m.score >= req.threshold
            && crate::matching::permits_auto_merge(m.score, req.auto_merge_threshold, &m.evidence)
    };
    let mut seen: std::collections::HashSet<(Uuid, Uuid)> = std::collections::HashSet::default();

    for (i, event) in events.iter().take(events_scanned).enumerate() {
        // The window of records that follow it in the page, then the blocked
        // candidates that window leaves out.
        let window =
            i + 1..events_scanned.min(i.saturating_add(req.max_candidates).saturating_add(1));
        let candidates: Vec<_> = window
            .clone()
            .chain(blocked[i].iter().copied().filter(|j| !window.contains(j)))
            .map(|j| events[j].clone())
            .collect();
        if candidates.is_empty() {
            continue;
        }
        // Score every pair and filter on the request's own threshold.
        // `find_matches` drops anything under the matcher's configured
        // threshold first (0.85 by default), so a request for a lower one,
        // such as the documented default of 0.7, used to change nothing.
        let matches = candidates
            .iter()
            .filter_map(|c| state.matcher.match_events(event, c, &frequencies).ok());
        for m in matches {
            // A proven pair is queued whatever its score; it is never merged
            // on that account merged (see `mergeable` below).
            if m.score < req.threshold && !m.evidence.is_proven() {
                continue;
            }
            // Normalize the pair key (low id first) so a symmetric
            // re-discovery of the same two events is deduplicated.
            let pair = if event.id < m.event.id {
                (event.id, m.event.id)
            } else {
                (m.event.id, event.id)
            };
            if !seen.insert(pair) {
                continue;
            }
            let mergeable = may_auto_merge(&m);
            found.push((
                crate::db::review_queue::NewReviewItem {
                    record_id_a: event.id,
                    record_id_b: m.event.id,
                    match_score: m.score,
                    match_quality: m.quality().into(),
                    detection_method: "batch_deduplication".into(),
                    score_breakdown: serde_json::to_value(&m.breakdown).ok(),
                    evidence: serde_json::to_value(&m.evidence).ok(),
                },
                mergeable,
            ));
        }
    }

    // Store every pair `pending` first (T-15). A pair already stored keeps
    // its status, so a person's earlier decision is never overridden by a
    // later scan: only a row still `pending` may be merged below.
    let new_items: Vec<_> = found.iter().map(|(item, _)| item.clone()).collect();
    let mut rows = match crate::db::review_queue::upsert(&state.db, &new_items).await {
        Ok(rows) => rows,
        Err(e) => {
            return ApiProblem::new(
                "database_error",
                format!("Failed to store review queue: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

    let mergeable: Vec<bool> = found.iter().map(|(_, m)| *m).collect();
    // The same test on the two events as the merge locked them: either may
    // have been edited since the scan read it.
    let still_may_merge = |main: &Event, duplicate: &Event| {
        state
            .matcher
            .match_events(main, duplicate, &frequencies)
            .is_ok_and(|m| may_auto_merge(&m))
    };
    let (auto_merged, auto_merge_failed) =
        merge_proven_pairs(&state, &mut rows, &mergeable, &created_at, &still_may_merge).await;

    let review_items: Vec<crate::models::ReviewQueueItem> =
        rows.iter().map(review_row_to_item).collect();
    let queued = review_items
        .iter()
        .filter(|r| r.status == crate::models::ReviewStatus::Pending)
        .count();

    let response = crate::models::BatchDeduplicationResponse {
        events_scanned,
        all_records_scanned,
        all_pairs_compared,
        next_after,
        duplicates_found: review_items.len(),
        auto_merged,
        auto_merge_failed,
        queued_for_review: queued,
        review_items,
    };
    ok(StatusCode::OK, response)
}

/// Merge each proven pair of a batch scan through the one merge path
/// (`merge_by_id`), returning how many merged and how many failed.
///
/// `rows[i]` is the stored row for a pair the gate let merge when
/// `mergeable[i]`. Only a row still `pending` is merged, so a person's
/// decision is never overridden. The survivor is the older event (earlier
/// `created_at`, then the lower id), so the record people have had longest
/// keeps its id. `still_may_merge` judges the pair again on the events the
/// merge locked. A merge that fails — an event already merged away earlier
/// in this scan, a pair edited since the scan read it and no longer proven,
/// a concurrent merge holding the row lock, a database error — leaves the row `pending` for a person, is counted, and does
/// not stop the scan.
async fn merge_proven_pairs(
    state: &AppState,
    rows: &mut [crate::db::review_queue::ReviewQueueRow],
    mergeable: &[bool],
    created_at: &std::collections::HashMap<Uuid, chrono::DateTime<chrono::Utc>>,
    still_may_merge: &MayMerge<'_>,
) -> (usize, usize) {
    let mut auto_merged = 0usize;
    let mut auto_merge_failed = 0usize;
    for (row, mergeable) in rows.iter_mut().zip(mergeable) {
        if !*mergeable || row.status != "pending" {
            continue;
        }
        let (a, b) = (row.record_id_a, row.record_id_b);
        let a_first = (created_at.get(&a), a) <= (created_at.get(&b), b);
        let (survivor, duplicate) = if a_first { (a, b) } else { (b, a) };
        match merge_by_id(state, survivor, duplicate, still_may_merge).await {
            Ok(_) => {
                auto_merged += 1;
                match crate::db::review_queue::mark_automerged(&state.db, row.id).await {
                    Ok(Some(updated)) => *row = updated,
                    // Decided by a person while the scan ran: the merge
                    // stands and the row keeps the person's status.
                    Ok(None) => {}
                    Err(e) => tracing::warn!(
                        "merged {duplicate} into {survivor} but could not mark the row: {e}"
                    ),
                }
            }
            Err(refused) => {
                tracing::warn!("auto-merge of {duplicate} into {survivor} refused: {refused:?}");
                auto_merge_failed += 1;
            }
        }
    }
    (auto_merged, auto_merge_failed)
}

/// Map a stored review-queue row onto the wire item shape.
fn review_row_to_item(
    row: &crate::db::review_queue::ReviewQueueRow,
) -> crate::models::ReviewQueueItem {
    use crate::models::ReviewStatus;
    crate::models::ReviewQueueItem {
        id: row.id,
        event_id_a: row.record_id_a,
        event_id_b: row.record_id_b,
        match_score: row.match_score,
        match_quality: row.match_quality.clone(),
        detection_method: row.detection_method.clone(),
        score_breakdown: row.score_breakdown.clone(),
        evidence: row
            .evidence
            .clone()
            .and_then(|v| serde_json::from_value(v).ok()),
        status: match row.status.as_str() {
            "confirmed" => ReviewStatus::Confirmed,
            "rejected" => ReviewStatus::Rejected,
            "automerged" => ReviewStatus::AutoMerged,
            _ => ReviewStatus::Pending,
        },
        reviewed_by: row.reviewed_by.clone(),
        created_at: row.created_at,
        reviewed_at: row.reviewed_at,
    }
}

/// Page sizes of `GET /api/events/review-queue`: a larger `limit` is
/// refused, not clamped (`agents/share/restful.md`).
const REVIEW_QUEUE_LIMITS: CursorLimits = CursorLimits {
    default_limit: 100,
    max_limit: 500,
};

/// Query parameters for `GET /api/events/review-queue`.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct ReviewQueueListQuery {
    /// Optional status-token filter (`pending` / `confirmed` /
    /// `rejected` / `automerged`).
    pub status: Option<String>,
    /// Page size (default 100, at most 500; anything else is a `422`). Read
    /// from the URI by [`CursorPage::new`], declared here for `OpenAPI`.
    #[param(value_type = Option<u64>)]
    pub limit: Option<String>,
    /// From the previous page's `Link: rel="next"`. Read from the URI by
    /// [`CursorPage::new`].
    pub cursor: Option<String>,
}

/// Response body for `GET /api/events/review-queue`.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReviewQueueListResponse {
    /// The stored review-queue items (newest first).
    pub items: Vec<crate::models::ReviewQueueItem>,
    /// Number of items returned.
    pub total: usize,
}

/// One operator verdict for a `pending` review item.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReviewDecision {
    /// Confirm the pair as a duplicate (ready for merge).
    Confirmed,
    /// Reject the pair (not a duplicate).
    Rejected,
}

/// Request body for `POST /api/events/review-queue/{id}/decision`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ReviewDecisionRequest {
    /// The verdict (`confirmed` or `rejected`).
    pub status: ReviewDecision,
}

#[utoipa::path(
    get,
    path = "/api/events/review-queue",
    tag = "deduplication",
    params(ReviewQueueListQuery),
    responses(
        (status = 200, description = "Stored review-queue items, newest first", body = ReviewQueueListResponse),
        (status = 422, description = "Unknown status token, or an invalid limit or cursor"),
        (status = 500, description = "Internal server error")
    )
)]
/// `GET /events/review-queue` — list the stored review queue (T-15).
///
/// Newest first, optionally filtered to one status. Pages by signed cursor:
/// `Link: rel="next"` while rows follow. A `limit` of zero or above 500 is
/// refused with a `422`, not clamped.
pub async fn get_review_queue(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<ReviewQueueListQuery>,
) -> impl IntoResponse {
    if let Some(status) = query.status.as_deref()
        && !matches!(status, "pending" | "confirmed" | "rejected" | "automerged")
    {
        return ApiProblem::new(
            "invalid_status",
            format!("unknown review status `{status}`"),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let page = match CursorPage::new(crate::cursor_key::key(), REVIEW_QUEUE_LIMITS, &uri) {
        Ok(page) => page,
        Err(refused) => {
            return ApiProblem::new("invalid_page", refused.to_string()).respond(refused.status());
        }
    };
    // One row beyond the page says whether more follow.
    match crate::db::review_queue::list(
        &state.db,
        query.status.as_deref(),
        page.offset(),
        page.limit().saturating_add(1),
    )
    .await
    {
        Ok(rows) => {
            let (rows, more) = page.split(rows);
            let items: Vec<_> = rows.iter().map(review_row_to_item).collect();
            let total = items.len();
            let mut response = ok(StatusCode::OK, ReviewQueueListResponse { items, total });
            if more && let Some(link) = page.next_link() {
                response.headers_mut().insert(LINK, link);
            }
            response
        }
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to list review queue: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[utoipa::path(
    post,
    path = "/api/events/review-queue/{id}/decision",
    tag = "deduplication",
    params(("id" = Uuid, Path, description = "Review item id")),
    request_body = ReviewDecisionRequest,
    responses(
        (status = 200, description = "The decided item", body = crate::models::ReviewQueueItem),
        (status = 404, description = "No review item with that id"),
        (status = 422, description = "The item is not pending, or the body is invalid"),
        (status = 500, description = "Internal server error")
    )
)]
/// `POST /events/review-queue/{id}/decision` — decide one `pending` item.
///
/// First writer wins, in SQL: only a `pending` item can be decided; an
/// already-decided item is a `422`, an unknown id a `404`. A decision
/// records the verdict only: confirming a pair does not merge it, which
/// stays `POST /api/events/merge`.
pub async fn review_decision(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<ReviewDecisionRequest>,
) -> impl IntoResponse {
    let token = match req.status {
        ReviewDecision::Confirmed => "confirmed",
        ReviewDecision::Rejected => "rejected",
    };
    match crate::db::review_queue::decide(&state.db, id, token, None).await {
        Ok(crate::db::review_queue::DecideOutcome::Decided(row)) => {
            ok(StatusCode::OK, review_row_to_item(&row))
        }
        Ok(crate::db::review_queue::DecideOutcome::NotFound) => {
            ApiProblem::new("not_found", format!("Review item {id} not found"))
                .respond(StatusCode::NOT_FOUND)
        }
        Ok(crate::db::review_queue::DecideOutcome::AlreadyDecided(current)) => ApiProblem::new(
            "already_decided",
            format!("item is `{current}`; only `pending` items can be decided"),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY),
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to decide review item: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

// ---------------------------------------------------------------------------
// Privacy: export + masked view
// ---------------------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/events/{id}/export",
    tag = "privacy",
    params(("id" = Uuid, Path, description = "Event UUID")),
    responses(
        (status = 200, description = "Event data export"),
        (status = 404, description = "Event not found")
    )
)]
/// `GET /events/{id}/export` — GDPR right-of-access export.
///
/// Serves HTTP `GET /api/events/{id}/export`. Returns the full,
/// *unmasked* event data as a JSON document via
/// [`export_event_data`](crate::privacy::export_event_data) — this is
/// the data-subject access path, so it intentionally returns complete
/// data (the masked view is the separate `/masked` endpoint).
///
/// # Errors
///
/// - `404 Not Found` — no active event has that `id`.
/// - `500 Internal Server Error` — the repository lookup failed.
pub async fn export_event_data(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    match state.event_repository.get_by_id(&id).await {
        Ok(Some(event)) => {
            let export = crate::privacy::export_event_data(&event);
            ok(StatusCode::OK, export)
        }
        Ok(None) => ApiProblem::new("not_found", format!("Event with id '{id}' not found"))
            .respond(StatusCode::NOT_FOUND),
        Err(e) => ApiProblem::new("database_error", format!("Failed to retrieve event: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[utoipa::path(
    get,
    path = "/api/events/{id}/masked",
    tag = "privacy",
    params(("id" = Uuid, Path, description = "Event UUID")),
    responses(
        (status = 200, description = "Masked event data"),
        (status = 404, description = "Event not found")
    )
)]
/// `GET /events/{id}/masked` — privacy-masked view of one event.
///
/// Serves HTTP `GET /api/events/{id}/masked`. Returns the event with
/// sensitive fields redacted by [`mask_event`](crate::privacy::mask_event):
/// identifier values (which often double as access tokens — only the
/// last few characters survive), party emails, and external party ids.
/// Use this for lower-trust display contexts where the full record
/// should not be exposed.
///
/// # Errors
///
/// - `404 Not Found` — no active event has that `id`.
/// - `500 Internal Server Error` — the repository lookup failed.
pub async fn get_event_masked(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    match state.event_repository.get_by_id(&id).await {
        Ok(Some(event)) => {
            let masked = crate::privacy::mask_event(&event);
            ok(StatusCode::OK, masked)
        }
        Ok(None) => ApiProblem::new("not_found", format!("Event with id '{id}' not found"))
            .respond(StatusCode::NOT_FOUND),
        Err(e) => ApiProblem::new("database_error", format!("Failed to retrieve event: {e}"))
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

// ---------------------------------------------------------------------------
// Audit
// ---------------------------------------------------------------------------

/// Query parameters for the entity / recent audit-log endpoints.
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct AuditLogQuery {
    /// Max log rows to return (defaults to 50, capped at 500).
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
}

/// Default `limit` for audit-log queries when unspecified.
fn default_audit_limit() -> i64 {
    50
}

#[utoipa::path(
    get,
    path = "/api/events/{id}/audit",
    tag = "audit",
    params(("id" = Uuid, Path, description = "Event UUID"), AuditLogQuery),
    responses((status = 200, description = "Audit logs retrieved"))
)]
/// `GET /events/{id}/audit` — audit trail for one event.
///
/// Serves HTTP `GET /api/events/{id}/audit`. Returns the audit-log
/// rows for the `"Event"` entity with the given `id`, newest first,
/// capped at 500 rows. An unknown id simply yields an empty list (no
/// `404`), since absence of audit history is a valid answer.
///
/// # Errors
///
/// - `500 Internal Server Error` — the audit-log query failed.
pub async fn get_event_audit_logs(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(params): Query<AuditLogQuery>,
) -> impl IntoResponse {
    let limit = params.limit.min(500);
    match state
        .audit_log
        .get_logs_for_entity("Event", id, u64::try_from(limit).unwrap_or(0))
        .await
    {
        Ok(logs) => ok(StatusCode::OK, logs),
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to retrieve audit logs: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[utoipa::path(
    get,
    path = "/api/audit/recent",
    tag = "audit",
    params(AuditLogQuery),
    responses((status = 200, description = "Recent audit logs retrieved"))
)]
/// `GET /audit/recent` — recent system-wide audit activity.
///
/// Serves HTTP `GET /api/audit/recent`. Returns the most recent
/// audit-log rows across all entities, newest first, capped at 500.
///
/// # Errors
///
/// - `500 Internal Server Error` — the audit-log query failed.
pub async fn get_recent_audit_logs(
    State(state): State<AppState>,
    Query(params): Query<AuditLogQuery>,
) -> impl IntoResponse {
    let limit = params.limit.min(500);
    match state
        .audit_log
        .get_recent_logs(u64::try_from(limit).unwrap_or(0))
        .await
    {
        Ok(logs) => ok(StatusCode::OK, logs),
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to retrieve audit logs: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// Query parameters for the per-user audit-log endpoint.
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct UserAuditLogQuery {
    /// The acting user id to filter the audit trail by.
    pub user_id: String,
    /// Max log rows to return (defaults to 50, capped at 500).
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
}

#[utoipa::path(
    get,
    path = "/api/audit/user",
    tag = "audit",
    params(UserAuditLogQuery),
    responses((status = 200, description = "User audit logs retrieved"))
)]
/// `GET /audit/user` — audit trail for one acting user.
///
/// Serves HTTP `GET /api/audit/user`. Returns audit-log rows whose
/// acting `user_id` matches the query parameter, newest first, capped
/// at 500 rows.
///
/// # Errors
///
/// - `500 Internal Server Error` — the audit-log query failed.
pub async fn get_user_audit_logs(
    State(state): State<AppState>,
    Query(params): Query<UserAuditLogQuery>,
) -> impl IntoResponse {
    let limit = params.limit.min(500);
    match state
        .audit_log
        .get_logs_by_user(&params.user_id, u64::try_from(limit).unwrap_or(0))
        .await
    {
        Ok(logs) => ok(StatusCode::OK, logs),
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to retrieve audit logs: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}
/// Default rows examined by the integrity endpoints.
pub const VERIFY_DEFAULT_LIMIT: u64 = 200;

/// Hard cap on rows examined in one call.
///
/// Record verification assembles each row through the repository — one
/// query per row — so an unbounded limit is a denial-of-service on a
/// large table (the SEC-M1 bound-every-input invariant).
pub const VERIFY_MAX_LIMIT: u64 = 1000;

/// Verify row-level record integrity.
///
/// `GET /api/records/verify?limit=200` — reassembles each record and
/// recomputes its SHA-256, SHA-3, and MAC, naming any row that differs.
pub async fn verify_record_integrity(
    State(state): State<AppState>,
    Query(params): Query<AuditLogQuery>,
) -> impl IntoResponse {
    let limit = u64::try_from(params.limit)
        .unwrap_or(VERIFY_DEFAULT_LIMIT)
        .clamp(1, VERIFY_MAX_LIMIT);
    let rows = match crate::db::rows_for_verification(&state.db, limit).await {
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
    // which is the point, since an identifier edit lives there.
    let mut records = Vec::with_capacity(rows.len());
    for row in rows {
        match crate::db::read_for_verification(&state.db, row.id).await {
            Ok(Some(event)) => {
                records.push(crate::compliance::record_integrity::StoredRecord {
                    event,
                    sha256: row.content_hash,
                    sha3: row.content_hash_sha3,
                    mac: row.content_mac,
                    active: row.active,
                });
            }
            // A row that vanished between the two queries is skipped
            // rather than reported: it is not a finding.
            Ok(None) => {}
            Err(e) => {
                return ApiProblem::new(
                    "database_error",
                    format!("Failed to assemble a record for verification: {e}"),
                )
                .respond(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    }
    (
        StatusCode::OK,
        Json(crate::compliance::record_integrity::verify(&records)),
    )
        .into_response()
}

/// Verify audit-row integrity.
///
/// `GET /api/audit/verify?limit=200` — recomputes each audit row's
/// SHA-256, SHA-3, and MAC, naming any row whose content was altered.
///
/// The unkeyed digests are checked too, not just the MAC: they are
/// written even when no key is configured, so on a default deployment
/// they are the only integrity these rows have.
pub async fn verify_audit_integrity(
    State(state): State<AppState>,
    Query(params): Query<AuditLogQuery>,
) -> impl IntoResponse {
    let limit = u64::try_from(params.limit)
        .unwrap_or(VERIFY_DEFAULT_LIMIT)
        .clamp(1, VERIFY_MAX_LIMIT);
    match state.audit_log.rows_for_verification(limit).await {
        Ok(rows) => (
            StatusCode::OK,
            Json(crate::compliance::audit_integrity::verify(&rows)),
        )
            .into_response(),
        Err(e) => ApiProblem::new(
            "database_error",
            format!("Failed to read audit rows for verification: {e}"),
        )
        .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}
