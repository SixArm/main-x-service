//! REST handlers for the Thing Service.

use crate::api::{ApiProblem, ok};
use axa::cursor_pagination::{CursorLimits, CursorPage, PageError};
use axa::extract::{Json, Path, Query};
use axum::extract::OriginalUri;
use axum::http::{Uri, header};
use axum::response::Response;
use axum::{extract::State, http::StatusCode, response::IntoResponse};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::state::AppState;
use crate::db::audit::AuditContext;
use crate::matching::confidence_label;
use crate::matching::evidence::{Evidence, frequencies_from, permits_auto_merge};
use crate::models::merge::{MergeRecord, MergeRequest, MergeResponse};
use crate::models::thing::Thing;
use crate::privacy::{gdpr_export, mask_thing};
use crate::streaming::{EventKind, ThingEvent};
use crate::validation::{normalize_thing, validate_thing};

/// Map a crate error to the HTTP status the REST layer returns for it.
///
/// The three caller-correctable errors get specific 4xx codes; everything
/// else (DB, search, pool, streaming, config) is an opaque 500.
fn status_for(err: &crate::Error) -> StatusCode {
    match err {
        crate::Error::NotFound => StatusCode::NOT_FOUND, // 404
        crate::Error::Validation(_) => StatusCode::UNPROCESSABLE_ENTITY, // 422
        crate::Error::Conflict(_) => StatusCode::CONFLICT, // 409
        _ => StatusCode::INTERNAL_SERVER_ERROR,          // 500
    }
}

/// The problem `code` for a crate error, matching [`status_for`].
fn code_for(err: &crate::Error) -> &'static str {
    match err {
        crate::Error::NotFound => "not_found",
        crate::Error::Validation(_) => "validation",
        crate::Error::Conflict(_) => "conflict",
        _ => "internal_error",
    }
}

/// Build a problem response from a crate error.
fn fail(err: &crate::Error) -> Response {
    ApiProblem::new(code_for(err), err.to_string()).respond(status_for(err))
}

/// Health-check payload.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Always `"healthy"` when the process is serving.
    pub status: String,
    /// Service name.
    pub service: String,
    /// Crate version.
    pub version: String,
}

/// Liveness probe.
#[utoipa::path(get, path = "/api/health", tag = "health",
    responses((status = 200, description = "Service healthy", body = HealthResponse)))]
pub async fn health() -> impl IntoResponse {
    Json(HealthResponse {
        status: "healthy".into(),
        service: "thing-service".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

/// Prometheus metrics endpoint (text-exposition format).
///
/// Renders [`crate::metrics::METRICS`] for scraping. Mounted at the
/// root (`/metrics.prom`) — not under `/api` — so a default Prometheus
/// scrape config (`metrics_path: /metrics.prom`) finds it.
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

/// Query parameters for `POST /api/things` (T-13): whether to mask
/// sensitive fields on the `409` duplicate-candidate body, same flag
/// name and default (`false`) as [`SearchQuery::mask_sensitive`].
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct CreateThingQuery {
    /// Mask sensitive fields on the `409` candidate list.
    pub mask_sensitive: Option<bool>,
}

/// Create a thing (with real-time duplicate detection).
#[utoipa::path(post, path = "/api/things", tag = "things",
    params(CreateThingQuery),
    request_body = Thing,
    responses(
        (status = 201, description = "Created", body = Thing),
        (status = 409, description = "Duplicate detected"),
        (status = 422, description = "Validation error"),
    ))]
pub async fn create_thing(
    State(state): State<AppState>,
    Query(q): Query<CreateThingQuery>,
    Json(mut thing): Json<Thing>,
) -> impl IntoResponse {
    // Normalize first (scheme-lowercase URLs, dedupe lists) so validation and
    // duplicate detection operate on the canonical form the record is stored in.
    normalize_thing(&mut thing);
    let errors = validate_thing(&thing);
    if !errors.is_empty() {
        // 422: well-formed JSON, but the record violates data-quality rules.
        return ApiProblem::new("validation", "thing failed validation")
            .with_errors(serde_json::to_value(errors).ok())
            .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }

    // `id` is server-managed (see `Thing::id`'s docs): a client that omits
    // it — now that the field is `#[serde(default)]` — arrives here as
    // the nil UUID. Mint a fresh one, the same pattern the event service
    // uses, so a hand-written create body never has to invent an id.
    if thing.id == Uuid::nil() {
        thing.id = Uuid::new_v4();
    }

    // Real-time duplicate detection: score against existing records and reject
    // if any candidate meets the configured match threshold.
    let candidates = find_candidates(&state, &thing, q.mask_sensitive.unwrap_or(false)).await;
    let dups: Vec<ScoredCandidate> = candidates
        .into_iter()
        .filter(|c| c.score >= state.matcher.threshold())
        .collect();
    if !dups.is_empty() {
        // 409: caller should resolve/merge rather than create a second record.
        return ApiProblem::new("duplicate_detected", "potential duplicates found")
            .with_errors(serde_json::to_value(dups).ok())
            .respond(StatusCode::CONFLICT);
    }

    match state.thing_repository.create(&thing).await {
        Ok(stored) => {
            // Post-write side effects are fire-and-forget: a failed index
            // update, event publish, or audit write must not fail the create
            // (the record is already durably persisted), so errors are dropped
            // with `let _ =`.
            if let Err(error) =
                crate::search::index_off_runtime(&state.search_engine, &stored).await
            {
                crate::metrics::METRICS
                    .thing_search_index_failures_total
                    .inc();
                tracing::warn!(%error, "search index index_thing failed");
            }
            let _ = state
                .event_publisher
                .publish(ThingEvent::new(
                    EventKind::ThingCreated,
                    stored.id,
                    serde_json::json!({ "name": stored.name }),
                ))
                .await;
            // Audit the post-image; only the new values exist on a create.
            if let Ok(v) = serde_json::to_value(&stored) {
                let _ = state
                    .audit_log
                    .log_create("thing", stored.id, v, &AuditContext::default())
                    .await;
            }
            // 201 Created with the stored (hydrated) record.
            ok(StatusCode::CREATED, stored)
        }
        Err(e) => fail(&e),
    }
}

/// Get a thing by id.
#[utoipa::path(get, path = "/api/things/{id}", tag = "things",
    params(("id" = Uuid, Path, description = "Thing id")),
    responses((status = 200, body = Thing), (status = 404, description = "Not found")))]
pub async fn get_thing(State(state): State<AppState>, Path(id): Path<Uuid>) -> impl IntoResponse {
    match state.thing_repository.get_by_id(&id).await {
        Ok(Some(t)) => ok(StatusCode::OK, t),
        Ok(None) => fail(&crate::Error::NotFound),
        Err(e) => fail(&e),
    }
}

/// Update a thing.
#[utoipa::path(put, path = "/api/things/{id}", tag = "things",
    params(("id" = Uuid, Path, description = "Thing id")),
    request_body = Thing,
    responses((status = 200, body = Thing), (status = 404, description = "Not found"),
        (status = 422, description = "Validation error")))]
pub async fn update_thing(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(mut thing): Json<Thing>,
) -> impl IntoResponse {
    thing.id = id;
    normalize_thing(&mut thing);
    let errors = validate_thing(&thing);
    if !errors.is_empty() {
        return ApiProblem::new("validation", "thing failed validation")
            .with_errors(serde_json::to_value(errors).ok())
            .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let old = state.thing_repository.get_by_id(&id).await.ok().flatten();
    match state.thing_repository.update(&thing).await {
        Ok(stored) => {
            if let Err(error) =
                crate::search::delete_off_runtime(&state.search_engine, &id.to_string()).await
            {
                crate::metrics::METRICS
                    .thing_search_index_failures_total
                    .inc();
                tracing::warn!(%error, "search index delete_thing failed");
            }
            if let Err(error) =
                crate::search::index_off_runtime(&state.search_engine, &stored).await
            {
                crate::metrics::METRICS
                    .thing_search_index_failures_total
                    .inc();
                tracing::warn!(%error, "search index index_thing failed");
            }
            let _ = state
                .event_publisher
                .publish(ThingEvent::new(
                    EventKind::ThingUpdated,
                    stored.id,
                    serde_json::json!({ "name": stored.name }),
                ))
                .await;
            if let (Some(old), Ok(new_v)) = (old, serde_json::to_value(&stored))
                && let Ok(old_v) = serde_json::to_value(&old)
            {
                let _ = state
                    .audit_log
                    .log_update("thing", stored.id, old_v, new_v, &AuditContext::default())
                    .await;
            }
            ok(StatusCode::OK, stored)
        }
        Err(e) => fail(&e),
    }
}

/// Soft-delete a thing.
#[utoipa::path(delete, path = "/api/things/{id}", tag = "things",
    params(("id" = Uuid, Path, description = "Thing id")),
    responses((status = 204, description = "Deleted"), (status = 404, description = "Not found")))]
pub async fn delete_thing(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    let old = state.thing_repository.get_by_id(&id).await.ok().flatten();
    match state.thing_repository.soft_delete(&id).await {
        Ok(()) => {
            if let Err(error) =
                crate::search::delete_off_runtime(&state.search_engine, &id.to_string()).await
            {
                crate::metrics::METRICS
                    .thing_search_index_failures_total
                    .inc();
                tracing::warn!(%error, "search index delete_thing failed");
            }
            let _ = state
                .event_publisher
                .publish(ThingEvent::new(
                    EventKind::ThingDeleted,
                    id,
                    serde_json::json!({}),
                ))
                .await;
            if let Some(old) = old
                && let Ok(v) = serde_json::to_value(&old)
            {
                let _ = state
                    .audit_log
                    .log_delete("thing", id, v, &AuditContext::default())
                    .await;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => fail(&e).into_response(),
    }
}

/// Search query parameters.
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct SearchQuery {
    /// Free-text query.
    pub q: Option<String>,
    /// Max results (default 10, capped at 100).
    pub limit: Option<usize>,
    /// Use fuzzy matching.
    pub fuzzy: Option<bool>,
    /// Mask sensitive fields in the results.
    pub mask_sensitive: Option<bool>,
}

/// Search response payload.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SearchResponse {
    /// The matched things (hydrated from the DB).
    pub results: Vec<Thing>,
    /// Number of results returned.
    pub total: usize,
}

/// Full-text / fuzzy thing search.
#[utoipa::path(get, path = "/api/things/search", tag = "search",
    params(SearchQuery),
    responses((status = 200, body = SearchResponse)))]
pub async fn search_things(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    // Observed when it drops, on every way out.
    let _timer = crate::metrics::METRICS
        .thing_search_duration_seconds
        .start_timer();
    // Clamp the caller-supplied limit (default 10) to a hard ceiling of 100
    // so a single request can never ask the index for an unbounded page.
    let limit = q.limit.unwrap_or(10).min(100);
    let query = q.q.unwrap_or_default();
    // Tantivy returns id strings; a failed query degrades to an empty page
    // rather than an error so search stays best-effort.
    let ids = if q.fuzzy.unwrap_or(false) {
        state.search_engine.fuzzy_search(&query, limit)
    } else {
        state.search_engine.search(&query, limit)
    }
    .unwrap_or_default();

    // Hydrate each hit from the DB (the index holds only ids), skipping any
    // that no longer resolve (e.g. soft-deleted between index and read).
    let mut results = Vec::new();
    for id in ids {
        if let Ok(uuid) = Uuid::parse_str(&id)
            && let Ok(Some(t)) = state.thing_repository.get_by_id(&uuid).await
        {
            results.push(if q.mask_sensitive.unwrap_or(false) {
                mask_thing(&t)
            } else {
                t
            });
        }
    }
    let total = results.len();
    ok(StatusCode::OK, SearchResponse { results, total })
}

/// Query parameters for `GET /api/things` (the plain collection list).
///
/// The page, `limit` and `cursor`, is read from the URI by
/// [`CursorPage::new`], and ignored here.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
pub struct ListQuery {
    /// Mask sensitive fields in the results.
    pub mask_sensitive: Option<bool>,
}

/// Default page size for `GET /api/things` — matches `/things/search`'s
/// own default so switching between the two surfaces doesn't surprise a
/// caller.
const LIST_DEFAULT_LIMIT: u64 = 10;
/// Largest page this endpoint will ever serve in one response. A bigger
/// `limit` is a `422`, never clamped, so a caller is not handed less than
/// it asked for without being told (`agents/share/restful.md`).
const LIST_MAX_LIMIT: u64 = 500;

/// The page sizes of `GET /api/things`. There is no offset bound: a
/// position comes only from a cursor this service signed, so reaching a
/// deep page means fetching every page before it.
const LIST_LIMITS: CursorLimits = CursorLimits {
    default_limit: LIST_DEFAULT_LIMIT,
    max_limit: LIST_MAX_LIMIT,
};

/// The page `uri` asks for, under [`LIST_LIMITS`]. Pure and
/// `State`-free, so it is unit-testable without an extractor.
fn resolve_list_page(uri: &Uri) -> Result<CursorPage, PageError> {
    CursorPage::new(crate::cursor_key::key(), LIST_LIMITS, uri)
}

/// A refused `limit` or `cursor` as a `422`, coded `invalid_page`. The
/// detail is [`PageError`]'s own, which quotes nothing the caller sent.
fn invalid_page(error: PageError) -> Response {
    ApiProblem::new("invalid_page", error.to_string()).respond(error.status())
}

/// `body` as JSON, with the page's `Link: rel="next"` when `more` says
/// rows follow.
fn with_next<T: Serialize>(page: &CursorPage, more: bool, body: T) -> Response {
    let mut response = (StatusCode::OK, Json(body)).into_response();
    if more && let Some(link) = page.next_link() {
        response.headers_mut().insert(header::LINK, link);
    }
    response
}

/// Collection-list response payload — the same `results` array as
/// [`SearchResponse`], so a caller that reads one reads the other.
///
/// There is no `total`: a count would describe rows the caller's policy
/// may hide, and whether more rows follow is the `Link: rel="next"`
/// header's to say (`agents/share/restful.md`).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ListResponse {
    /// The things on this page.
    pub results: Vec<Thing>,
}

/// Enumerate every active thing, database-backed and paginated.
///
/// `GET /api/things[?limit=&cursor=]` — the genuine "list the
/// collection" endpoint, distinct from `/things/search`: there was
/// previously no way to enumerate things at all (T-15) — `q="*"`
/// tokenises to nothing and `/things/search` returns zero hits
/// regardless of how many records exist, so an operator had to already
/// know a search term. This endpoint pages
/// [`crate::db::ThingRepository::list`] directly (already used
/// internally by `/things/deduplicate`'s scan and the FHIR search
/// scan), so its answer is only ever as stale as the database itself.
///
/// Returns `200` with a [`ListResponse`], newest first, and a
/// `Link: rel="next"` header carrying a signed cursor while more rows
/// follow (from [`axa::cursor_pagination`]). Omitting `limit` returns the
/// first `LIST_DEFAULT_LIMIT` rows. A `limit` that is zero, not a
/// number, or above `LIST_MAX_LIMIT`, or a cursor this service did not
/// sign for this query, is a `422` coded `invalid_page`.
#[utoipa::path(get, path = "/api/things", tag = "things",
    params(ListQuery),
    responses((status = 200, body = ListResponse), (status = 422)))]
pub async fn list_things(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<ListQuery>,
) -> Response {
    let page = match resolve_list_page(&uri) {
        Ok(page) => page,
        Err(error) => return invalid_page(error),
    };
    let mask_sensitive = q.mask_sensitive.unwrap_or(false);
    // A database failure is a 500, not an empty page: an empty list would
    // tell the caller there are no things.
    let things = match state
        .thing_repository
        .list(page.limit() + 1, page.offset())
        .await
    {
        Ok(rows) => rows,
        Err(e) => return fail(&e),
    };
    let (things, more) = page.split(things);
    let results: Vec<Thing> = things
        .into_iter()
        .map(|t| if mask_sensitive { mask_thing(&t) } else { t })
        .collect();
    with_next(&page, more, ListResponse { results })
}

/// A scored candidate thing returned by match / duplicate endpoints.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ScoredCandidate {
    /// The candidate thing.
    pub thing: Thing,
    /// Overall match score in `[0.0, 1.0]`.
    pub score: f64,
    /// Confidence band (`certain`/`probable`/`possible`/`unlikely`).
    pub confidence: String,
    /// The matcher's match evidence for the pair (match-evidence.md):
    /// bits, fields compared, contradictions, strength and per-term
    /// listing. Component names and bits only, never field values, so it
    /// is returned unchanged when `thing` is masked.
    #[schema(value_type = MatchEvidenceSchema)]
    pub evidence: Evidence,
}

/// The `OpenAPI` shape of the matcher's `Evidence`
/// (`agents/share/match-evidence.md` §5, §8). Schema only: the wire value
/// is `thing_matcher::Evidence` serialized verbatim.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MatchEvidenceSchema {
    /// Sum of the components' log-likelihood weights, in bits.
    pub weight_bits: f64,
    /// Components both records held (identifiers count as one).
    pub fields_compared: u32,
    /// Hard conflicts; any one makes the strength `contradicted`.
    pub contradictions: Vec<MatchContradictionSchema>,
    /// The verdict. Only `proven` permits an automatic merge.
    pub strength: MatchStrengthSchema,
    /// Every term of the sum; their `bits` add up to `weight_bits`.
    pub components: Vec<MatchComponentBitsSchema>,
}

/// The `OpenAPI` shape of one evidence contradiction.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MatchContradictionSchema {
    /// What conflicts, e.g. `identifier:isbn` (a scheme, never a value).
    pub field: String,
}

/// The `OpenAPI` shape of one evidence term.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MatchComponentBitsSchema {
    /// The component, e.g. `name`, `identifier`, `contradiction:identifier:isbn`.
    pub component: String,
    /// Bits this term added, after any discount or adjustment.
    pub bits: f64,
    /// Discounted as a non-strongest member of a correlated group.
    pub correlated: bool,
    /// Agreement weight taken from the value's own frequency.
    pub frequency_adjusted: bool,
}

/// The `OpenAPI` shape of the evidence strength.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchStrengthSchema {
    /// A contradiction rules the pair out of any automatic merge.
    Contradicted,
    /// The evidence clears the proof bar, with no contradiction.
    Proven,
    /// A match with no contradiction, short of proof: review, never auto-merge.
    Consistent,
    /// Not a match.
    NonMatch,
}

/// Name-search hits scored per probe, and the most candidates returned.
const NAME_BLOCK: usize = 50;

/// Most records sharing the probe's exact name that are also scored.
const SAME_NAME_MAX: i64 = 1_000;

/// The records to score against a probe: those chosen by its name, and every
/// record sharing a globally unique identifier with it.
async fn candidate_ids(state: &AppState, thing: &Thing) -> Vec<Uuid> {
    let mut ids = name_candidate_ids(state, &thing.name).await;
    // A shared globally unique identifier is decisive whatever the name.
    match crate::db::ids_with_identifier(&state.db, &thing.identifiers, SAME_NAME_MAX).await {
        Ok(shared) => {
            let seen: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
            ids.extend(shared.into_iter().filter(|id| !seen.contains(id)));
        }
        Err(error) => tracing::warn!(%error, "identifier lookup failed"),
    }
    ids
}

/// The candidates chosen by name: the name-search hits and, when that block
/// is full and so may have left some out, every record with exactly that name.
async fn name_candidate_ids(state: &AppState, name: &str) -> Vec<Uuid> {
    let hits = state
        .search_engine
        .search_by_name(name, NAME_BLOCK)
        .unwrap_or_default();
    let full = hits.len() >= NAME_BLOCK;
    let mut ids: Vec<Uuid> = hits
        .iter()
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect();
    if !full {
        return ids;
    }
    match crate::db::ids_with_name(&state.db, name, SAME_NAME_MAX).await {
        Ok(same) => {
            if same.len() >= usize::try_from(SAME_NAME_MAX).unwrap_or(usize::MAX) {
                tracing::warn!(
                    limit = SAME_NAME_MAX,
                    "more records share this name than are compared; a duplicate may be missed"
                );
            }
            let seen: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
            ids.extend(same.into_iter().filter(|id| !seen.contains(id)));
        }
        Err(error) => tracing::warn!(%error, "same-name lookup failed"),
    }
    ids
}

/// Score a request thing against existing records, sorted descending.
///
/// `mask_sensitive`: when `true`, each candidate's `thing` is redacted
/// via [`mask_thing`] before being returned — the same function and
/// default `search_things` uses. Per `agents/share/security.md`
/// invariant 5, a bulk/aggregate read (candidates found via a
/// duplicate probe) must never reveal more than the equivalent single
/// `GET` would; without this, a caller who cannot see a thing's full
/// record via `GET` could still recover it by posting a near-duplicate
/// probe to `check-duplicates` or `create` (T-13).
async fn find_candidates(
    state: &AppState,
    thing: &Thing,
    mask_sensitive: bool,
) -> Vec<ScoredCandidate> {
    // Blocking step: use the name index to fetch up to 50 likely candidates
    // rather than scoring the whole table. This bounds the O(candidates) scoring
    // loop below.
    let ids = candidate_ids(state, thing).await;
    // Value frequencies for the evidence (match-evidence.md §7): the
    // cached table, rebuilt lazily when older than ten minutes.
    let frequencies = state.frequencies.current(&state.thing_repository).await;
    let mut out = Vec::new();
    for uuid in ids {
        // Never score a record against itself (matters on update/dedup paths).
        if uuid == thing.id {
            continue;
        }
        if let Ok(Some(existing)) = state.thing_repository.get_by_id(&uuid).await {
            let r = state
                .matcher
                .score_with_frequencies(thing, &existing, frequencies.as_ref());
            out.push(ScoredCandidate {
                thing: if mask_sensitive {
                    mask_thing(&existing)
                } else {
                    existing
                },
                score: r.score,
                confidence: confidence_label(&r.confidence).to_string(),
                evidence: r.evidence,
            });
        }
    }
    // Highest score first; treat NaN/incomparable as equal so the sort is total.
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out.truncate(NAME_BLOCK);
    out
}

/// Match a candidate thing against existing records. Out of T-13's
/// scope (never masked): a caller of `/match` supplies the probe
/// record explicitly to compare it, unlike `check-duplicates`/`create`,
/// where the probe is a record the caller is trying to *persist* and
/// masking closes the "recover a hidden record via a near-duplicate
/// probe" path those two endpoints are exposed to.
#[utoipa::path(post, path = "/api/things/match", tag = "matching",
    request_body = Thing,
    responses((status = 200, body = [ScoredCandidate])))]
pub async fn match_thing(
    State(state): State<AppState>,
    Json(thing): Json<Thing>,
) -> impl IntoResponse {
    let candidates = find_candidates(&state, &thing, false).await;
    crate::metrics::METRICS.record_match(candidates.iter().map(|c| c.score));
    ok(StatusCode::OK, candidates)
}

/// Duplicate-check response.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DuplicateCheckResponse {
    /// Whether any candidate scored at/above the match threshold.
    pub duplicates_found: bool,
    /// The scored candidates.
    pub candidates: Vec<ScoredCandidate>,
}

/// Query parameters for `check-duplicates` (T-13): whether to mask
/// sensitive fields on the returned candidates, same flag name and
/// default (`false`) as [`SearchQuery::mask_sensitive`].
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct CheckDuplicatesQuery {
    /// Mask sensitive fields on the returned candidates.
    pub mask_sensitive: Option<bool>,
}

/// Check for duplicates without creating a record.
#[utoipa::path(post, path = "/api/things/check-duplicates", tag = "matching",
    params(CheckDuplicatesQuery),
    request_body = Thing,
    responses((status = 200, body = DuplicateCheckResponse)))]
pub async fn check_duplicates(
    State(state): State<AppState>,
    Query(q): Query<CheckDuplicatesQuery>,
    Json(thing): Json<Thing>,
) -> impl IntoResponse {
    let candidates = find_candidates(&state, &thing, q.mask_sensitive.unwrap_or(false)).await;
    let threshold = state.matcher.threshold();
    let duplicates_found = candidates.iter().any(|c| c.score >= threshold);
    ok(
        StatusCode::OK,
        DuplicateCheckResponse {
            duplicates_found,
            candidates,
        },
    )
}

/// Fold a duplicate into the survivor (spec §6.4): identifiers,
/// `alternate_names`, `same_as` and `images` the survivor lacks are carried
/// across, and the duplicate's name becomes an alternate name. Before this
/// the merge stored the survivor unchanged, so the duplicate's identifiers
/// survived only in the JSON snapshot.
fn transfer_thing_data(main: &Thing, duplicate: &Thing) -> Thing {
    fn union<T: Clone + PartialEq>(into: &mut Vec<T>, from: &[T]) {
        for item in from {
            if !into.contains(item) {
                into.push(item.clone());
            }
        }
    }
    let mut merged = main.clone();
    union(&mut merged.identifiers, &duplicate.identifiers);
    union(&mut merged.alternate_names, &duplicate.alternate_names);
    union(&mut merged.same_as, &duplicate.same_as);
    union(&mut merged.images, &duplicate.images);
    if duplicate.name != merged.name {
        union(
            &mut merged.alternate_names,
            std::slice::from_ref(&duplicate.name),
        );
    }
    merged
}

/// Merge a duplicate thing into a surviving main thing.
#[utoipa::path(post, path = "/api/things/merge", tag = "matching",
    request_body = MergeRequest,
    responses((status = 200, body = MergeResponse), (status = 404, description = "Not found")))]
pub async fn merge_things(
    State(state): State<AppState>,
    Json(req): Json<MergeRequest>,
) -> impl IntoResponse {
    // SEC-B5: a record cannot be merged into itself. With `main ==
    // duplicate` the merge applies the survivor and then soft-deletes the
    // same id, so the record is gone. Refused before any read, as person,
    // course and the controller-style services already do.
    if req.main_thing_id == req.duplicate_thing_id {
        return ApiProblem::new(
            "invalid_merge",
            "main_thing_id and duplicate_thing_id must differ".to_string(),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let main = match state.thing_repository.get_by_id(&req.main_thing_id).await {
        Ok(Some(t)) => t,
        Ok(None) => {
            return ApiProblem::new("not_found", "main thing not found")
                .respond(StatusCode::NOT_FOUND);
        }
        Err(e) => {
            return fail(&e);
        }
    };
    let dup = match state
        .thing_repository
        .get_by_id(&req.duplicate_thing_id)
        .await
    {
        Ok(Some(t)) => t,
        Ok(None) => {
            return ApiProblem::new("not_found", "duplicate thing not found")
                .respond(StatusCode::NOT_FOUND);
        }
        Err(e) => {
            return fail(&e);
        }
    };

    let transferred = serde_json::to_value(&dup).ok();
    let main = transfer_thing_data(&main, &dup);
    // Atomic merge: the survivor's row + the duplicate's soft-delete (and,
    // under the outbox transport, the `Merged`+`Deleted` outbox rows)
    // commit in one transaction. Merge-history, search sync, and the
    // in-memory event stay here in the handler.
    let main = match state.thing_repository.merge(&main, &dup.id).await {
        Ok(t) => t,
        Err(e) => {
            return fail(&e);
        }
    };
    if let Err(error) =
        crate::search::delete_off_runtime(&state.search_engine, &dup.id.to_string()).await
    {
        crate::metrics::METRICS
            .thing_search_index_failures_total
            .inc();
        tracing::warn!(%error, "search index delete_thing failed");
    }
    // The survivor gained the duplicate's names and identifiers.
    if let Err(error) = crate::search::index_off_runtime(&state.search_engine, &main).await {
        crate::metrics::METRICS
            .thing_search_index_failures_total
            .inc();
        tracing::warn!(%error, "search index of merge survivor failed");
    }

    let record = MergeRecord {
        id: Uuid::new_v4(),
        main_thing_id: main.id,
        duplicate_thing_id: dup.id,
        merge_reason: req.merge_reason.clone(),
        transferred_data: transferred,
        merged_at: chrono::Utc::now(),
    };
    let record = match state.thing_repository.record_merge(&record).await {
        Ok(r) => r,
        Err(e) => {
            return fail(&e);
        }
    };
    let _ = state
        .event_publisher
        .publish(ThingEvent::new(
            EventKind::ThingMerged,
            main.id,
            serde_json::json!({ "duplicate": dup.id }),
        ))
        .await;

    ok(
        StatusCode::OK,
        MergeResponse {
            merge_record: record,
            main_thing: main,
        },
    )
}

/// Batch-deduplication request.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct BatchDeduplicationRequest {
    /// Match threshold (default 0.7).
    #[serde(default)]
    pub threshold: Option<f64>,
    /// Max candidates to scan: default 100, at most
    /// [`DEDUPLICATE_MAX_CANDIDATES`]. Every pair of them is scored, so a
    /// larger value is refused with `422` rather than clamped.
    #[serde(default)]
    pub max_candidates: Option<u64>,
    /// Score at or above which a pair whose evidence is `proven` is marked
    /// `automerged` (default [`DEFAULT_AUTO_MERGE_THRESHOLD`]). A pair
    /// whose evidence is `consistent` or `contradicted` stays `pending`
    /// whatever its score (match-evidence.md §4).
    #[serde(default)]
    pub auto_merge_threshold: Option<f64>,
    /// Continue after this record: the previous response's `next_after`.
    #[serde(default)]
    pub after: Option<Uuid>,
}

/// Default [`BatchDeduplicationRequest::auto_merge_threshold`], the
/// person/worker services' value.
pub const DEFAULT_AUTO_MERGE_THRESHOLD: f64 = 0.95;

/// The most active things one `POST /api/things/deduplicate` scans. The
/// scan scores every pair, about half a million at this cap, so an
/// unbounded value would let one request occupy the service for as long
/// as the table is large (SEC-M1, bound every input).
pub const DEDUPLICATE_MAX_CANDIDATES: u64 = 1_000;

/// Review disposition of one queued duplicate pair. Serialized with the
/// family's lowercase wire tokens (`pending`, `confirmed`, `rejected`,
/// `automerged`), matching the person/worker services.
#[derive(Debug, Clone, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReviewStatus {
    /// Awaiting manual review.
    Pending,
    /// Confirmed as a duplicate — ready for merge.
    Confirmed,
    /// Rejected — not a duplicate.
    Rejected,
    /// Auto-merged: score at or above the auto-merge threshold **and**
    /// evidence `proven`. Marked only; the merge itself is not executed
    /// by the scan.
    AutoMerged,
}

/// One candidate duplicate pair emitted by the batch scan, mirroring the
/// person/worker review-item shape (`detection_method` included) so the
/// family front-ends can render one review queue. Items persist in the
/// stored `review_queue` and are decided via the decision endpoint.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReviewQueueItem {
    /// Server-generated review-item id.
    pub id: Uuid,
    /// First thing in the candidate pair.
    pub thing_id_a: Uuid,
    /// Second thing in the candidate pair.
    pub thing_id_b: Uuid,
    /// Overall match score for the pair, in `[0.0, 1.0]`.
    pub match_score: f64,
    /// Confidence band label (lowercased `MatchConfidence` variant).
    pub match_quality: String,
    /// How the pair was detected (always `batch_deduplication` here).
    pub detection_method: String,
    /// Per-component score breakdown explaining [`match_score`](Self::match_score)
    /// (spec §13 T-12) — the matcher's own `MatchBreakdown`,
    /// serialized verbatim. `None` only for a row scanned before this field
    /// existed.
    pub score_breakdown: Option<serde_json::Value>,
    /// The matcher's match evidence for the pair (match-evidence.md),
    /// which decided whether it could be auto-merged. `None` only for a
    /// row scanned before the field existed.
    #[schema(value_type = Option<MatchEvidenceSchema>)]
    pub evidence: Option<Evidence>,
    /// Current review state.
    pub status: ReviewStatus,
    /// Reviewer identity recorded by the decision endpoint, if decided.
    pub reviewed_by: Option<String>,
    /// When the item was produced.
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// When the decision was recorded, if decided.
    pub reviewed_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Batch-deduplication response.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BatchDeduplicationResponse {
    /// Number of things scanned.
    pub things_scanned: usize,
    /// Every active record was loaded as a scan probe; `false` means some
    /// were left out.
    pub all_records_scanned: bool,
    /// Every pair of active records was scored.
    pub all_pairs_compared: bool,
    /// Pass as `after` to scan the records this request did not reach;
    /// absent when none are left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_after: Option<Uuid>,
    /// Number of duplicate pairs found.
    pub duplicates_found: usize,
    /// Number of pairs marked `automerged`: score at or above the
    /// auto-merge threshold with `proven` evidence. Marked only; the scan
    /// executes no merge.
    pub auto_merged: usize,
    /// Number of pairs queued for human review (`pending`).
    pub queued_for_review: usize,
    /// The queued candidate pairs.
    pub review_items: Vec<ReviewQueueItem>,
}

/// The stored form of one scanned pair.
fn new_review_item(r: &ReviewQueueItem) -> crate::db::review_queue::NewReviewItem {
    crate::db::review_queue::NewReviewItem {
        record_id_a: r.thing_id_a,
        record_id_b: r.thing_id_b,
        match_score: r.match_score,
        match_quality: r.match_quality.clone(),
        detection_method: r.detection_method.clone(),
        score_breakdown: r.score_breakdown.clone(),
        evidence: r
            .evidence
            .as_ref()
            .and_then(|e| serde_json::to_value(e).ok()),
        status: review_status_token(&r.status).to_string(),
    }
}

/// Batch deduplication scan over all active things.
#[allow(clippy::too_many_lines)] // linear scan, persist, report
#[utoipa::path(post, path = "/api/things/deduplicate", tag = "matching",
    request_body = BatchDeduplicationRequest,
    responses((status = 200, body = BatchDeduplicationResponse)))]
pub async fn deduplicate(
    State(state): State<AppState>,
    Json(req): Json<BatchDeduplicationRequest>,
) -> impl IntoResponse {
    // Scan at most `max_candidates` active records (default 100), then compare
    // every unordered pair. The cost is O(n^2) in the scanned set, so the cap
    // bounds the work; the threshold defaults to the matcher's configured one.
    let limit = req.max_candidates.unwrap_or(100);
    if limit > DEDUPLICATE_MAX_CANDIDATES {
        return ApiProblem::new(
            "validation",
            format!("max_candidates must be at most {DEDUPLICATE_MAX_CANDIDATES}"),
        )
        .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let auto_merge_threshold = req
        .auto_merge_threshold
        .unwrap_or(DEFAULT_AUTO_MERGE_THRESHOLD);
    if !auto_merge_threshold.is_finite() {
        return ApiProblem::new("validation", "auto_merge_threshold must be a finite number")
            .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let threshold = req.threshold.unwrap_or_else(|| state.matcher.threshold());
    if limit == 0 {
        return ApiProblem::new("validation", "max_candidates must be at least 1")
            .respond(StatusCode::UNPROCESSABLE_ENTITY);
    }
    if let Some(after) = req.after {
        match state.thing_repository.row_exists(&after).await {
            Ok(true) => {}
            Ok(false) => {
                return ApiProblem::new("validation", "after names no thing")
                    .respond(StatusCode::UNPROCESSABLE_ENTITY);
            }
            Err(e) => return fail(&e),
        }
    }
    // One more than the scan takes, to tell whether any are left.
    let mut things = match state
        .thing_repository
        .list_before(req.after, limit + 1)
        .await
    {
        Ok(rows) => rows,
        Err(e) => return fail(&e),
    };
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = things.len() > take;
    things.truncate(take);
    let next_after = if more {
        things.last().map(|record| record.id)
    } else {
        None
    };
    let all_records_scanned = req.after.is_none() && !more;
    let scanned = things.len();
    // With records outside this page, find each probe's likely duplicates
    // among them, as `check-duplicates` does.
    let mut outside: Vec<(usize, usize)> = Vec::new();
    if !all_records_scanned {
        let page: std::collections::HashSet<Uuid> = things.iter().map(|r| r.id).collect();
        // Where each record outside the page was loaded to.
        let mut at: std::collections::HashMap<Uuid, usize> = std::collections::HashMap::new();
        for i in 0..scanned {
            for id in candidate_ids(&state, &things[i]).await {
                if page.contains(&id) {
                    continue;
                }
                let j = if let Some(j) = at.get(&id) {
                    *j
                } else {
                    let record = match state.thing_repository.get_by_id(&id).await {
                        Ok(Some(record)) => record,
                        // Deleted, or the index lags the table.
                        Ok(None) => continue,
                        Err(e) => return fail(&e),
                    };
                    at.insert(id, things.len());
                    things.push(record);
                    things.len() - 1
                };
                outside.push((i, j));
            }
            tokio::task::yield_now().await;
        }
    }
    // Value frequencies from the records this scan loaded
    // (match-evidence.md §7); below the minimum population, none.
    let frequencies = frequencies_from(&things);
    let mut review_items = Vec::new();
    // Upper-triangular over the page, so each pair is scored once and no
    // record is compared with itself; then the pairs reaching out. Every
    // pair at or above the threshold becomes a review item: `automerged`
    // only when the score clears the auto-merge threshold AND the evidence
    // is `proven`, else `pending`.
    let within = (0..scanned).flat_map(|i| (i + 1..scanned).map(move |j| (i, j)));
    for (i, j) in within.chain(outside) {
        let result = state
            .matcher
            .score_with_frequencies(&things[i], &things[j], &frequencies);
        if result.score >= threshold {
            // The auto-merge gate (match-evidence.md §4).
            let status = if permits_auto_merge(result.score, auto_merge_threshold, &result.evidence)
            {
                ReviewStatus::AutoMerged
            } else {
                ReviewStatus::Pending
            };
            review_items.push(ReviewQueueItem {
                id: Uuid::new_v4(),
                thing_id_a: things[i].id,
                thing_id_b: things[j].id,
                match_score: result.score,
                match_quality: confidence_label(&result.confidence).to_string(),
                detection_method: "batch_deduplication".to_string(),
                score_breakdown: serde_json::to_value(&result.breakdown).ok(),
                evidence: Some(result.evidence),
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
    let new_items: Vec<_> = review_items.iter().map(new_review_item).collect();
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
    let review_items: Vec<ReviewQueueItem> = rows.iter().map(review_row_to_item).collect();
    let duplicates_found = review_items.len();
    let queued_for_review = review_items
        .iter()
        .filter(|r| r.status == ReviewStatus::Pending)
        .count();
    let auto_merged = review_items
        .iter()
        .filter(|r| r.status == ReviewStatus::AutoMerged)
        .count();
    ok(
        StatusCode::OK,
        BatchDeduplicationResponse {
            things_scanned: scanned,
            all_records_scanned,
            // Every pair is scored only when one page held every record.
            all_pairs_compared: all_records_scanned,
            next_after,
            duplicates_found,
            auto_merged,
            queued_for_review,
            review_items,
        },
    )
}

/// One operator verdict for a `pending` review item.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReviewDecision {
    /// Confirm the pair as a duplicate (ready for merge).
    Confirmed,
    /// Reject the pair (not a duplicate).
    Rejected,
}

/// Request body for `POST /api/things/review-queue/{id}/decision`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ReviewDecisionRequest {
    /// The verdict (`confirmed` or `rejected`).
    pub status: ReviewDecision,
}

/// Query parameters for the review-queue list endpoint.
#[derive(Debug, Deserialize, IntoParams)]
pub struct ReviewQueueListQuery {
    /// Optional status-token filter (`pending` / `confirmed` /
    /// `rejected` / `automerged`).
    pub status: Option<String>,
    /// Page size (default 100, at most 500; anything else is a `422`).
    /// Read from the URI by [`CursorPage::new`], declared here for the
    /// `OpenAPI` document.
    #[param(value_type = Option<u64>)]
    pub limit: Option<String>,
    /// The signed position from a previous page's `Link: rel="next"`.
    /// Read from the URI by [`CursorPage::new`].
    pub cursor: Option<String>,
}

/// Review-queue page sizes: 100 when none is asked for, and a `limit`
/// above 500 refused with a `422`, never clamped.
const REVIEW_QUEUE_LIMITS: CursorLimits = CursorLimits {
    default_limit: 100,
    max_limit: 500,
};

/// Response body for `GET /api/things/review-queue`.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReviewQueueListResponse {
    /// The stored review-queue items on this page (newest first).
    pub items: Vec<ReviewQueueItem>,
    /// Number of items on this page, not in the queue: whether more
    /// follow is the `Link: rel="next"` header's answer.
    pub total: usize,
}

// ─── Review queue (stored) ──────────────────────────────────────────────────

/// The lowercase wire token for a review status.
fn review_status_token(status: &ReviewStatus) -> &'static str {
    match status {
        ReviewStatus::Pending => "pending",
        ReviewStatus::Confirmed => "confirmed",
        ReviewStatus::Rejected => "rejected",
        ReviewStatus::AutoMerged => "automerged",
    }
}

/// Parse a stored status token (unknown tokens read as `pending`).
fn parse_review_status(token: &str) -> ReviewStatus {
    match token {
        "confirmed" => ReviewStatus::Confirmed,
        "rejected" => ReviewStatus::Rejected,
        "automerged" => ReviewStatus::AutoMerged,
        _ => ReviewStatus::Pending,
    }
}

/// Map a stored review-queue row onto the wire item shape.
fn review_row_to_item(row: &crate::db::review_queue::ReviewQueueRow) -> ReviewQueueItem {
    ReviewQueueItem {
        id: row.id,
        thing_id_a: row.record_id_a,
        thing_id_b: row.record_id_b,
        match_score: row.match_score,
        match_quality: row.match_quality.clone(),
        detection_method: row.detection_method.clone(),
        score_breakdown: row.score_breakdown.clone(),
        // An unreadable stored value reads as "no evidence recorded"
        // rather than failing the whole list.
        evidence: row
            .evidence
            .clone()
            .and_then(|v| serde_json::from_value(v).ok()),
        status: parse_review_status(&row.status),
        reviewed_by: row.reviewed_by.clone(),
        created_at: row.created_at,
        reviewed_at: row.reviewed_at,
    }
}

/// List the stored deduplication review queue (newest first), one page
/// at a time: `?limit=&cursor=`, with a `Link: rel="next"` header while
/// more rows follow (`agents/share/restful.md` §Pagination).
#[utoipa::path(get, path = "/api/things/review-queue", tag = "matching",
    params(ReviewQueueListQuery),
    responses(
        (status = 200, description = "Stored review-queue items", body = ReviewQueueListResponse),
        (status = 422, description = "Unknown status token, or an invalid limit or cursor"),
        (status = 500, description = "Internal server error")))]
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
    let page = match CursorPage::new(crate::cursor_key::key(), REVIEW_QUEUE_LIMITS, &uri) {
        Ok(page) => page,
        Err(refused) => return invalid_page(refused),
    };
    match crate::db::review_queue::list(
        &state.db,
        query.status.as_deref(),
        page.offset(),
        page.limit() + 1,
    )
    .await
    {
        Ok(rows) => {
            let (rows, more_follow) = page.split(rows);
            let items: Vec<ReviewQueueItem> = rows.iter().map(review_row_to_item).collect();
            let total = items.len();
            with_next(&page, more_follow, ReviewQueueListResponse { items, total })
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
#[utoipa::path(post, path = "/api/things/review-queue/{id}/decision", tag = "matching",
    request_body = ReviewDecisionRequest,
    responses(
        (status = 200, description = "The decided item", body = ReviewQueueItem),
        (status = 404, description = "No review item with that id"),
        (status = 422, description = "Item already decided"),
        (status = 500, description = "Internal server error")))]
pub async fn review_decision(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<ReviewDecisionRequest>,
) -> axum::response::Response {
    let token = match req.status {
        ReviewDecision::Confirmed => "confirmed",
        ReviewDecision::Rejected => "rejected",
    };
    // No optional-claims extractor exists in this service yet (accepted
    // drift from person/worker), so the reviewer identity is not
    // recorded here.
    match crate::db::review_queue::decide(&state.db, id, token, None).await {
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

/// GDPR data export for one thing.
#[utoipa::path(get, path = "/api/things/{id}/export", tag = "privacy",
    params(("id" = Uuid, Path, description = "Thing id")),
    responses((status = 200, description = "Full thing export"), (status = 404, description = "Not found")))]
pub async fn export_thing_data(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    match state.thing_repository.get_by_id(&id).await {
        Ok(Some(t)) => ok(StatusCode::OK, gdpr_export(&t)),
        Ok(None) => ApiProblem::new("not_found", "thing not found").respond(StatusCode::NOT_FOUND),
        Err(e) => fail(&e),
    }
}

/// Masked thing view.
#[utoipa::path(get, path = "/api/things/{id}/masked", tag = "privacy",
    params(("id" = Uuid, Path, description = "Thing id")),
    responses((status = 200, body = Thing), (status = 404, description = "Not found")))]
pub async fn masked_thing(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    match state.thing_repository.get_by_id(&id).await {
        Ok(Some(t)) => ok(StatusCode::OK, mask_thing(&t)),
        Ok(None) => fail(&crate::Error::NotFound),
        Err(e) => fail(&e),
    }
}

/// Audit-query parameters.
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct AuditQuery {
    /// Max rows (default 50, capped at 500).
    pub limit: Option<u64>,
}

/// Audit log for one thing.
#[utoipa::path(get, path = "/api/things/{id}/audit", tag = "audit",
    params(("id" = Uuid, Path, description = "Thing id"), AuditQuery),
    responses((status = 200, body = [crate::db::audit::AuditEntry])))]
pub async fn audit_for_thing(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<AuditQuery>,
) -> impl IntoResponse {
    let limit = q.limit.unwrap_or(50).min(500);
    match state.audit_log.list_for_entity(id, limit).await {
        Ok(entries) => ok(StatusCode::OK, entries),
        Err(e) => fail(&e),
    }
}

/// Recent system-wide audit activity.
#[utoipa::path(get, path = "/api/audit/recent", tag = "audit",
    params(AuditQuery),
    responses((status = 200, body = [crate::db::audit::AuditEntry])))]
pub async fn audit_recent(
    State(state): State<AppState>,
    Query(q): Query<AuditQuery>,
) -> impl IntoResponse {
    let limit = q.limit.unwrap_or(50).min(500);
    match state.audit_log.list_recent(limit).await {
        Ok(entries) => ok(StatusCode::OK, entries),
        Err(e) => fail(&e),
    }
}

/// Default rows examined by the integrity endpoints.
pub const VERIFY_DEFAULT_LIMIT: u64 = 200;

/// Hard cap on rows examined in one call.
///
/// Record verification assembles each row through the repository — one
/// query per row — so an unbounded limit is a denial-of-service on a
/// large table (the SEC-M1 bound-every-input invariant). The cap is
/// lower than the sibling axa services' because their rows are a single
/// JSONB read and these are not.
pub const VERIFY_MAX_LIMIT: u64 = 1000;

/// Verify row-level record integrity.
///
/// `GET /api/records/verify?limit=200` — reassembles each record and
/// recomputes its three digests, naming any row that differs.
pub async fn verify_record_integrity(
    State(state): State<AppState>,
    Query(params): Query<AuditQuery>,
) -> impl IntoResponse {
    let limit = params
        .limit
        .unwrap_or(VERIFY_DEFAULT_LIMIT)
        .clamp(1, VERIFY_MAX_LIMIT);
    let rows = match crate::db::rows_for_verification(&state.db, limit).await {
        Ok(rows) => rows,
        Err(e) => {
            return ApiProblem::new(
                "database_error",
                format!("Failed to read records for verification: {e}"),
            )
            .respond(StatusCode::INTERNAL_SERVER_ERROR)
            .into_response();
        }
    };

    // Assemble each record so the digest covers the child tables too —
    // which is the whole point, since an identifier edit lives there.
    let mut records = Vec::with_capacity(rows.len());
    for row in rows {
        match crate::db::read_for_verification(&state.db, row.id).await {
            Ok(Some(thing)) => records.push(crate::compliance::record_integrity::StoredRecord {
                thing,
                sha256: row.content_hash,
                sha3: row.content_hash_sha3,
                mac: row.content_mac,
                is_deleted: row.is_deleted,
            }),
            // A row that vanished between the two queries is skipped
            // rather than reported: it is not a finding.
            Ok(None) => {}
            Err(e) => {
                return ApiProblem::new(
                    "database_error",
                    format!("Failed to assemble a record for verification: {e}"),
                )
                .respond(StatusCode::INTERNAL_SERVER_ERROR)
                .into_response();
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
    Query(params): Query<AuditQuery>,
) -> impl IntoResponse {
    let limit = params
        .limit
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
        .respond(StatusCode::INTERNAL_SERVER_ERROR)
        .into_response(),
    }
}

#[cfg(test)]
mod review_report_tests {
    use super::*;

    /// The review-status wire tokens are the family's lowercase form
    /// (matching person/worker), and a report serializes the full
    /// person-shaped item including `detection_method`.
    #[test]
    fn review_status_wire_tokens_are_lowercase() {
        let value = serde_json::to_value(ReviewStatus::Pending).unwrap();
        assert_eq!(value, serde_json::json!("pending"));
        let value = serde_json::to_value(ReviewStatus::AutoMerged).unwrap();
        assert_eq!(value, serde_json::json!("automerged"));
        let item = ReviewQueueItem {
            id: Uuid::new_v4(),
            thing_id_a: Uuid::new_v4(),
            thing_id_b: Uuid::new_v4(),
            match_score: 0.91,
            match_quality: "probable".to_string(),
            detection_method: "batch_deduplication".to_string(),
            score_breakdown: None,
            evidence: None,
            status: ReviewStatus::Pending,
            reviewed_by: None,
            created_at: chrono::Utc::now(),
            reviewed_at: None,
        };
        let value = serde_json::to_value(&item).unwrap();
        assert_eq!(value["detection_method"], "batch_deduplication");
        assert_eq!(value["status"], "pending");
        assert!(value["evidence"].is_null());
    }

    fn stored_row(evidence: Option<serde_json::Value>) -> crate::db::review_queue::ReviewQueueRow {
        crate::db::review_queue::ReviewQueueRow {
            id: Uuid::new_v4(),
            record_id_a: Uuid::new_v4(),
            record_id_b: Uuid::new_v4(),
            match_score: 0.97,
            match_quality: "certain".to_string(),
            detection_method: "batch_deduplication".to_string(),
            score_breakdown: None,
            evidence,
            status: "pending".to_string(),
            reviewed_by: None,
            created_at: chrono::Utc::now(),
            reviewed_at: None,
        }
    }

    /// A row stored before the `evidence` column (NULL) reads back as no
    /// evidence; evidence JSON written before the matcher's `components`
    /// field still deserialises; an unreadable value is no evidence, not
    /// a failed list.
    #[test]
    fn stored_evidence_reads_back_old_and_new_shapes() {
        assert!(review_row_to_item(&stored_row(None)).evidence.is_none());

        let old = serde_json::json!({
            "weight_bits": 9.9,
            "fields_compared": 1,
            "contradictions": [],
            "strength": "consistent"
        });
        let item = review_row_to_item(&stored_row(Some(old)));
        let evidence = item.evidence.expect("old evidence JSON deserialises");
        assert_eq!(
            evidence.strength,
            crate::matching::evidence::MatchStrength::Consistent
        );
        assert!(evidence.components.is_empty());

        let junk = serde_json::json!({ "strength": 7 });
        assert!(
            review_row_to_item(&stored_row(Some(junk)))
                .evidence
                .is_none()
        );
    }

    /// A request written before `auto_merge_threshold` still parses, with
    /// the default threshold.
    #[test]
    fn deduplicate_request_without_auto_merge_threshold_parses() {
        let req: BatchDeduplicationRequest =
            serde_json::from_value(serde_json::json!({ "threshold": 0.8 })).unwrap();
        assert!(req.auto_merge_threshold.is_none());
    }
    /// Only the two operator verdicts parse as decisions.
    #[test]
    fn decision_wire_tokens() {
        let ok: ReviewDecisionRequest =
            serde_json::from_value(serde_json::json!({"status": "confirmed"})).unwrap();
        assert_eq!(ok.status, ReviewDecision::Confirmed);
        assert!(
            serde_json::from_value::<ReviewDecisionRequest>(
                serde_json::json!({"status": "pending"})
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod list_things_tests {
    //! Pure, DB-free pins for T-15's page rules
    //! (`agents/share/restful.md`). The request-level walk over every
    //! page lives in `tests/`, where a real database is available.
    use super::{
        LIST_DEFAULT_LIMIT, LIST_MAX_LIMIT, ListResponse, invalid_page, resolve_list_page,
        with_next,
    };
    use axum::http::StatusCode;

    fn page(
        query: &str,
    ) -> Result<axa::cursor_pagination::CursorPage, axa::cursor_pagination::PageError> {
        let uri = format!("/api/things{query}").parse().unwrap();
        resolve_list_page(&uri)
    }

    /// Omitting `limit` resolves to the default page from the start —
    /// the common "just show me things" call.
    #[test]
    fn absent_params_resolve_to_the_default_from_zero() {
        let page = page("").unwrap();
        assert_eq!((page.limit(), page.offset()), (LIST_DEFAULT_LIMIT, 0));
    }

    /// A limit up to the maximum is taken as asked.
    #[test]
    fn a_limit_up_to_the_maximum_is_taken() {
        assert_eq!(page("?limit=25").unwrap().limit(), 25);
        assert_eq!(
            page(&format!("?limit={LIST_MAX_LIMIT}")).unwrap().limit(),
            LIST_MAX_LIMIT
        );
    }

    /// A zero, unparseable, or oversized limit is refused as a `422`
    /// coded `invalid_page`, never clamped or defaulted.
    #[test]
    fn a_bad_limit_is_refused() {
        for refused in [
            "?limit=0",
            "?limit=lots",
            &format!("?limit={}", LIST_MAX_LIMIT + 1),
        ] {
            let error = page(refused).unwrap_err();
            assert_eq!(
                invalid_page(error).status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{refused}"
            );
        }
    }

    /// A cursor this service did not sign, such as a caller's own offset
    /// in disguise, is refused rather than read.
    #[test]
    fn an_unsigned_cursor_is_refused() {
        assert!(page("?cursor=AQAAAAAAAAAK").is_err());
    }

    /// The next link is only sent while more rows follow.
    #[test]
    fn the_next_link_follows_more() {
        let page = page("?mask_sensitive=true&limit=2").unwrap();
        let more = with_next(&page, true, ListResponse { results: vec![] });
        let link = more.headers()["link"].to_str().unwrap();
        assert!(
            link.starts_with("</api/things?mask_sensitive=true&limit=2&cursor="),
            "{link}"
        );
        assert!(link.ends_with(r#">; rel="next""#), "{link}");
        assert!(
            with_next(&page, false, ListResponse { results: vec![] })
                .headers()
                .get("link")
                .is_none()
        );
    }
}
