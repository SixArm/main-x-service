//! Care-pathway CRUD + matching endpoints.
//!
//! The API DTO is `care_pathway_matcher::CarePathway` itself — the
//! service stores it verbatim (as JSON) and matches with the canonical
//! `care-pathway-matcher` engine, so there is no separate model or
//! adapter to drift.

use axa::cursor_pagination::{CursorLimits, CursorPage};
use axa::error::ErrorDetail;
use axa::extract::{Json, Path, Query};
use axa::prelude::*;
use axum::extract::OriginalUri;
use axum::http::StatusCode;
use care_pathway_matcher::{CarePathway, Evidence, MatchConfig, MatchingEngine};
use serde::{Deserialize, Serialize};

use crate::auth::{AuthUser, MaybeAuthUser};
use crate::compliance::disclosure::{self, AccessContext};
use crate::compliance::erasure;
use crate::metrics::Metrics;
use crate::models::audit_logs::Model as AuditModel;
use crate::models::care_pathways::Model as PathwayModel;
use crate::models::merge_records::Model as MergeRecordModel;
use crate::streaming;

/// Historical cap on how many stored pathways `check-duplicates` once
/// scanned in-memory, before spec §13 T-6's search-blocked candidates
/// landed.
///
/// `check-duplicates` no longer scans at all — it blocks on the search
/// index instead (see `check_duplicates` and
/// [`CHECK_DUPLICATES_CANDIDATE_LIMIT`]). The constant lives on as the
/// **batch** scan cap: `POST /api/care-pathways/deduplicate` (spec §13
/// CP-T1, `crate::controllers::review_queue::deduplicate`) loads up to
/// this many active rows and scores every unordered pair once — a
/// genuine in-memory scan is exactly what that endpoint is for, unlike
/// `check-duplicates`.
pub const CHECK_DUPLICATES_SCAN_CAP: u64 = 1000;

/// Maximum number of **blocked candidates** `check-duplicates` scores a
/// query against.
///
/// The search index supplies these, so this bounds how many *plausible*
/// records are scored rather than how much of the table is read — which
/// is what removes the old scale cliff, where record 1001 was
/// unreachable however obvious a duplicate it was.
pub const CHECK_DUPLICATES_CANDIDATE_LIMIT: usize = 200;

/// Most namesakes scored beyond the search candidates.
const SAME_NAME_MAX: i64 = 1_000;

/// The records to score against `query`: the index's candidates and, when
/// they fill [`CHECK_DUPLICATES_CANDIDATE_LIMIT`] and so may have left some
/// out, every record with exactly its name (up to 1,000).
///
/// A failed namesake lookup is logged and leaves the index's candidates.
pub(crate) async fn candidate_pids(
    db: &sqlx::PgPool,
    index: &crate::search::SearchEngine,
    query: &CarePathway,
) -> crate::search::Result<Vec<uuid::Uuid>> {
    let hits = index.candidates(query, CHECK_DUPLICATES_CANDIDATE_LIMIT)?;
    let mut pids = parse_pids(&hits);
    if hits.len() < CHECK_DUPLICATES_CANDIDATE_LIMIT {
        return Ok(pids);
    }
    match PathwayModel::pids_with_name(db, &query.name, SAME_NAME_MAX).await {
        Ok(same) => {
            if same.len() >= usize::try_from(SAME_NAME_MAX).unwrap_or(usize::MAX) {
                tracing::warn!(
                    limit = SAME_NAME_MAX,
                    "more namesakes than are compared; a duplicate may be missed"
                );
            }
            let seen: std::collections::HashSet<uuid::Uuid> = pids.iter().copied().collect();
            pids.extend(same.into_iter().filter(|pid| !seen.contains(pid)));
        }
        Err(error) => tracing::warn!(%error, "namesake lookup failed"),
    }
    Ok(pids)
}

/// Default page size of `GET /api/care-pathways` (spec §6.2): what a
/// request with no `?limit=` gets.
pub const LIST_CAP: u64 = 100;

/// Default page size of `GET /api/care-pathways/search` (spec §6.2).
pub const SEARCH_CAP: u64 = 50;

// ─── Pagination (agents/share/restful.md) ───────────────────────────────

/// Largest page any collection read will serve. A bigger `limit` is a
/// `422`, never clamped, so a caller is not handed less than it asked
/// for without being told.
pub const MAX_LIMIT: u64 = 500;

/// The page sizes of a collection read whose default page is
/// `default_limit`. There is no offset bound: a position comes only from
/// a cursor this service signed, so reaching a deep page means fetching
/// every page before it.
const fn limits(default_limit: u64) -> CursorLimits {
    CursorLimits {
        default_limit,
        max_limit: MAX_LIMIT,
    }
}

/// `rows` as a bare JSON array, with the page's `Link: rel="next"` when
/// `more` says rows follow.
fn with_next<T: Serialize>(page: &CursorPage, more: bool, rows: Vec<T>) -> Response {
    let mut response = Json(rows).into_response();
    if more && let Some(link) = page.next_link() {
        response
            .headers_mut()
            .insert(axum::http::header::LINK, link);
    }
    response
}

/// Parse index hits into UUIDs, dropping any that will not parse.
///
/// A malformed stored id can only come from a corrupted index, and the
/// right response is to ignore that hit rather than fail a search that
/// has other perfectly good results.
pub(crate) fn parse_pids(hits: &[String]) -> Vec<uuid::Uuid> {
    hits.iter()
        .filter_map(|s| match uuid::Uuid::parse_str(s) {
            Ok(id) => Some(id),
            Err(err) => {
                tracing::warn!(hit = %s, error = %err, "index hit is not a UUID; ignoring");
                None
            }
        })
        .collect()
}

/// Validate an incoming `CarePathway` payload.
///
/// Family convention (OQ-1 resolution): validation failures return
/// `422 Unprocessable Entity`, matching the person/place services.
/// axa has no `unprocessable_entity` helper, so this uses
/// `Error::CustomError(StatusCode::UNPROCESSABLE_ENTITY, …)`.
///
/// The concrete rules — required `name`, and ICD-10 / ICD-11 / SNOMED CT
/// code-format checks on `condition_codes` — live in
/// [`crate::validation`]; every problem found is reported in one
/// response so the caller can fix them in a single round-trip.
///
/// # Errors
///
/// Returns a `422` error when `name` is blank or any `condition_codes`
/// entry is malformed for its declared coding system.
pub fn validate(pathway: &CarePathway) -> Result<()> {
    let problems = crate::validation::problems(pathway);
    if problems.is_empty() {
        return Ok(());
    }
    Err(Error::CustomError(
        StatusCode::UNPROCESSABLE_ENTITY,
        ErrorDetail::new("validation", problems.join("; ")),
    ))
}

/// Map a refused read-audit write to `503 Service Unavailable`.
///
/// `503` rather than `500`: nothing is wrong with the request, and
/// nothing was disclosed — the service is temporarily unable to account
/// for a read, so it declines to serve one. The status is also
/// retryable, which is the correct signal for a transient audit-store
/// failure. Only reachable when `CARE_PATHWAY_AUDIT_FAIL_CLOSED` is on
/// (see [`crate::compliance::disclosure::fail_closed`]).
fn audit_unavailable(_: crate::compliance::disclosure::AuditWriteRefused) -> Error {
    Error::CustomError(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorDetail::new(
            "audit_unavailable",
            "the access could not be recorded in the audit trail, so the read was refused",
        ),
    )
}

/// Map a record-level authorization rejection (`(status, reason)`) to a
/// axa error response. `403` = the policy denied the action given the
/// record's attributes; `401` = a fail-safe when claims are missing
/// behind the guard.
pub(super) fn record_rejection((status, reason): (StatusCode, String)) -> Error {
    let code = if status == StatusCode::FORBIDDEN {
        "forbidden"
    } else {
        "unauthorized"
    };
    Error::CustomError(status, ErrorDetail::new(code, &reason))
}

/// Whether a merge request folds a record into itself.
///
/// `POST /merge` rejects this with `422` (spec §6.8): folding a record
/// into itself is a no-op that would still soft-delete the only copy.
/// Compared as UUIDs, as the lookup reads them, because one UUID has many
/// spellings (upper case, no hyphens) and a string comparison would let
/// such a pair through to retire its own survivor. A value that is not a
/// UUID is compared as written; the lookup then refuses it. Pure, so the
/// guard is unit-testable without a database; the `404`-on-unknown-pid
/// path still requires the DB.
#[must_use]
fn is_self_merge(main_pid: &str, duplicate_pid: &str) -> bool {
    match (
        uuid::Uuid::parse_str(main_pid),
        uuid::Uuid::parse_str(duplicate_pid),
    ) {
        (Ok(main), Ok(duplicate)) => main == duplicate,
        _ => main_pid == duplicate_pid,
    }
}

/// Lightweight reference to a stored pathway: the public id plus the
/// denormalised name. Returned by create/update/list/search instead of
/// the full payload, so callers can render a link without a second fetch.
#[derive(Debug, Serialize)]
struct PathwayRef {
    /// The pathway's public id (UUID), as a string.
    pid: String,
    /// The pathway's denormalised display name.
    name: String,
}

impl PathwayRef {
    /// Project a stored [`PathwayModel`] row down to its `{pid, name}`
    /// reference. Used wherever a handler returns rows without the body.
    fn of(m: &PathwayModel) -> Self {
        Self {
            pid: m.pid.to_string(),
            name: m.name.clone(),
        }
    }
}

/// Filter `rows` down to the ones `caller`'s record-level ABAC policy
/// allows to read, projecting each survivor to a [`PathwayRef`].
///
/// `get_one`/`get_export` already run [`crate::auth::authorize_record`]
/// per pathway; `list` and `search` did not, so a policy that **denies**
/// read on some pathways (e.g. a `resource.sensitive_setting`-gated
/// rule, as `get_one`'s own docs describe) still let those pathways'
/// pid + name leak through the collection endpoints even though the
/// direct `GET /{pid}` would `403` — a collection read disclosing more
/// than the equivalent single read (spec CP-T2;
/// `agents/share/security.md` invariant 5). A denied row is **omitted**,
/// not surfaced with an error, since the array as a whole still succeeds
/// for the rows the caller may see.
///
/// There is no `mask` **obligation** step here (unlike `get_one`): a
/// [`PathwayRef`] carries only `{pid, name}` — it never held
/// `provider_name`/`provider_id` to begin with, so there is nothing left
/// for that obligation to redact on this projection.
///
/// With `CARE_PATHWAY_REQUIRE_AUTH` off (the default) or no configured
/// deny rule, `authorize_record` never denies, so this is a no-op and
/// every row passes through unchanged.
///
/// # Errors
///
/// Propagates a row's stored-JSON parse failure.
fn readable_refs(rows: &[PathwayModel], caller: &MaybeAuthUser) -> Result<Vec<PathwayRef>> {
    let mut refs = Vec::with_capacity(rows.len());
    for row in rows {
        let pathway = row.to_pathway()?;
        let attrs = crate::auth::care_pathway_resource_attrs(&pathway);
        if crate::auth::authorize_record(caller, authentication_verifier::Action::Read, &attrs)
            .is_ok()
        {
            refs.push(PathwayRef::of(row));
        }
    }
    Ok(refs)
}

/// Request body for `POST /match`: a query plus the explicit candidate
/// list to rank it against. Nothing is persisted — this is pure scoring.
#[derive(Debug, Deserialize)]
struct MatchRequest {
    /// The pathway to score against each candidate.
    query: CarePathway,
    /// The candidate pathways to rank by match score.
    candidates: Vec<CarePathway>,
}

/// Query string for `GET /search`: the (optional) `q` term and the
/// retrieval-mode flags. Absent or blank `q` is rejected by the handler
/// as a `400`. The page, `limit` and `cursor`, is read from the URI by
/// [`CursorPage::new`], and ignored here.
#[derive(Debug, Deserialize)]
struct SearchParams {
    /// The full-text query.
    q: Option<String>,
    /// Typo-tolerant retrieval (Levenshtein ≤ 2) instead of exact terms.
    #[serde(default)]
    fuzzy: bool,
    /// Phonetic (Soundex) retrieval; takes precedence over `fuzzy`.
    #[serde(default)]
    phonetic: bool,
}

/// Request body for `POST /merge`: which duplicate folds into which
/// survivor, with an optional reason recorded in the merge history.
#[derive(Debug, Deserialize)]
struct MergeRequest {
    /// The surviving pathway's public id.
    main_pid: String,
    /// The duplicate to merge in and soft-delete.
    duplicate_pid: String,
    /// Optional operator-supplied reason, recorded in the merge history.
    #[serde(default)]
    reason: Option<String>,
}

/// A scored `check-duplicates` hit: a stored pathway that matched the
/// query above the engine threshold, with its score and classification.
#[derive(Debug, Serialize)]
struct ScoredRef {
    /// The matched pathway's public id (UUID), as a string.
    pid: String,
    /// The matched pathway's display name.
    name: String,
    /// Overall match score in `[0.0, 1.0]`.
    score: f64,
    /// Human-readable confidence band (the matcher's `Confidence` debug).
    confidence: String,
    /// Whether the engine classified this as a match (always `true` here,
    /// since non-matches are filtered out before this struct is built).
    is_match: bool,
    /// The matcher's match evidence for the pair
    /// (`agents/share/match-evidence.md`): how much the data proves,
    /// beside `score`. Component names and bits only, never field
    /// values, so it reveals nothing the caller could not already read.
    evidence: Evidence,
}

/// Create a care pathway.
///
/// `POST /api/care-pathways` — request body is a [`CarePathway`]; response
/// is a [`PathwayRef`] (`{pid, name}`). Validates first (`422` on blank
/// name / malformed codes), inserts, audits, and publishes a `Created`
/// event. `caller` is the optional bearer identity, stamped as the audit
/// `actor` and event actor when present.
///
/// # Errors
///
/// `422` on validation failure; otherwise propagates DB/serialization
/// errors.
#[debug_handler]
async fn create(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(pathway): Json<CarePathway>,
) -> Result<Response> {
    validate(&pathway)?;
    // Write + `Created` event, atomic under the active transport (`outbox`
    // shares one transaction; `memory` keeps today's ring-buffer path).
    let model = streaming::create_and_emit(&ctx.db, &pathway, caller.actor()).await?;
    Metrics::global().care_pathway_created_total.inc();
    // Audit is written inside `create_and_emit` (in the outbox transaction
    // under `outbox`; best-effort under `memory`) — see `streaming`.
    format::json(PathwayRef::of(&model))
}

/// Fetch a care pathway by public id.
///
/// `GET /api/care-pathways/{pid}` — response is the full stored
/// [`CarePathway`], unless the record-level ABAC decision carries the
/// `mask` **obligation**, in which case the redacted view
/// ([`crate::privacy::mask_pathway`]) is returned instead — that is how
/// a deployment grants a partial read without a second endpoint. `404`
/// when `pid` is unknown or soft-deleted.
///
/// **Audited as a read** (HIPAA §164.312(b)) when
/// `CARE_PATHWAY_AUDIT_READS` is on, carrying the caller's declared
/// purpose-of-use and disclosure recipient. The audit row is written only
/// on a successful, authorized read: a `404` or a `403` disclosed
/// nothing, and recording it would pollute the §164.528 accounting with
/// accesses that never happened.
///
/// # Errors
///
/// `404` when no active row has that `pid`; `403` when the record-level
/// ABAC policy denies reading this specific pathway (e.g. a
/// `resource.sensitive_setting`-gated rule) with enforcement on;
/// otherwise DB/parse errors.
#[debug_handler]
async fn get_one(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> Result<Response> {
    let model = PathwayModel::find_by_pid(&ctx.db, &pid)
        .await
        .map_err(super::model_not_found)?;
    let pathway = model.to_pathway()?;
    let obligations = crate::auth::authorize_record(
        &caller,
        authentication_verifier::Action::Read,
        &crate::auth::care_pathway_resource_attrs(&pathway),
    )
    .map_err(record_rejection)?;
    disclosure::record_access(
        &ctx.db,
        model.pid,
        disclosure::action::READ,
        caller.actor(),
        &access,
    )
    .await
    .map_err(audit_unavailable)?;
    if crate::auth::is_masked(&obligations) {
        format::json(crate::privacy::mask_pathway(&pathway))
    } else {
        format::json(pathway)
    }
}

/// The masked view of a care pathway.
///
/// `GET /api/care-pathways/{pid}/masked`. Returns `200` with the record
/// redacted per [`crate::privacy::mask_pathway`] — provider name and
/// provider id — regardless of the caller's policy. `404` for an unknown
/// pid, and the refusal `GET /{pid}` gives to a caller who may not read
/// the record (UPD-2).
///
/// Distinct from the `mask` obligation on `GET /{pid}`: that one is the
/// deployment deciding what a caller may see, while this endpoint is a
/// caller *asking* for the redacted form (a screen share, a support
/// call, an export preview).
#[debug_handler]
async fn get_masked(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let model = PathwayModel::find_by_pid(&ctx.db, &pid)
        .await
        .map_err(super::model_not_found)?;
    let pathway = model.to_pathway()?;
    crate::auth::authorize_record(
        &caller,
        authentication_verifier::Action::Read,
        &crate::auth::care_pathway_resource_attrs(&pathway),
    )
    .map_err(record_rejection)?;
    format::json(crate::privacy::mask_pathway(&pathway))
}

/// GDPR right-of-access export for one care pathway.
///
/// `GET /api/care-pathways/{pid}/export`. Returns `200` with the
/// envelope from [`crate::privacy::export_pathway`]; `404` for an
/// unknown pid.
///
/// **Every export is audited** as a disclosure (HIPAA §164.528), exactly
/// like a read but under [`disclosure::action::EXPORT`] — a bulk or
/// single-subject extract of clinical data is itself a compliance event.
///
/// A caller the policy would mask gets a **masked** export, and the
/// envelope says so — an access request answered with redactions must
/// not look like a complete answer.
///
/// # Errors
///
/// `404` when no active row has that `pid`; `403` when the record-level
/// ABAC policy denies reading this specific pathway; otherwise DB/parse
/// errors, or a `503` when the export could not be recorded on the
/// audit trail.
#[debug_handler]
async fn get_export(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> Result<Response> {
    let model = PathwayModel::find_by_pid(&ctx.db, &pid)
        .await
        .map_err(super::model_not_found)?;
    let pathway = model.to_pathway()?;
    let obligations = crate::auth::authorize_record(
        &caller,
        authentication_verifier::Action::Read,
        &crate::auth::care_pathway_resource_attrs(&pathway),
    )
    .map_err(record_rejection)?;
    let masked = crate::auth::is_masked(&obligations);
    disclosure::record_access(
        &ctx.db,
        model.pid,
        disclosure::action::EXPORT,
        caller.actor(),
        &access,
    )
    .await
    .map_err(audit_unavailable)?;
    format::json(crate::privacy::export_pathway(
        &pathway,
        &model.pid.to_string(),
        masked,
    ))
}

/// Replace a care pathway's payload.
///
/// `PUT /api/care-pathways/{pid}` — request body is a [`CarePathway`];
/// response is a [`PathwayRef`]. Validates, replaces the stored payload,
/// audits, and publishes an `Updated` event.
///
/// The record-level `write` decision is taken on the **stored** pathway,
/// read under the row lock the write then holds (UPD-2).
///
/// # Errors
///
/// `422` on validation failure, `404` on unknown `pid`, `403` when the
/// policy denies the write or masks the record for the caller.
#[debug_handler]
async fn update(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(pathway): Json<CarePathway>,
) -> Result<Response> {
    validate(&pathway)?;
    let (txn, model) = PathwayModel::lock(&ctx.db, &pid)
        .await
        .map_err(super::model_not_found)?;
    crate::auth::authorize_record_write(
        &caller,
        authentication_verifier::Action::Write,
        &model.to_pathway()?,
    )
    .map_err(record_rejection)?;
    // Update + `Updated` event, atomic under the active transport.
    let updated = streaming::update_and_emit(&ctx.db, txn, model, &pathway, caller.actor()).await?;
    Metrics::global().care_pathway_updated_total.inc();
    // Audit is written inside `update_and_emit` (see `streaming`).
    format::json(PathwayRef::of(&updated))
}

/// Soft-delete a care pathway.
///
/// `DELETE /api/care-pathways/{pid}` — marks the row inactive and stamps
/// `deleted_at`; the row is retained for audit. Audits with `None`
/// snapshot and publishes a `Deleted` event. Response is empty JSON. The
/// record-level `delete` decision is taken on the locked row, as
/// [`update`] does.
///
/// # Errors
///
/// `404` when `pid` is unknown or already deleted; `403` when the policy
/// denies the delete or masks the record for the caller.
#[debug_handler]
async fn remove(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let (txn, model) = PathwayModel::lock(&ctx.db, &pid)
        .await
        .map_err(super::model_not_found)?;
    crate::auth::authorize_record_write(
        &caller,
        authentication_verifier::Action::Delete,
        &model.to_pathway()?,
    )
    .map_err(record_rejection)?;
    // Soft-delete + `Deleted` event, atomic under the active transport.
    streaming::delete_and_emit(&ctx.db, txn, model, caller.actor()).await?;
    Metrics::global().care_pathway_deleted_total.inc();
    // Audit is written inside `delete_and_emit` (see `streaming`).
    format::empty_json()
}

/// List active care pathways, one page at a time.
///
/// `GET /api/care-pathways[?limit=&cursor=]` — response is a
/// `[PathwayRef]` array, newest first, with a `Link: rel="next"` header
/// while more rows follow (`agents/share/restful.md`). Omitting `limit`
/// returns the first [`LIST_CAP`] rows. A `limit` above [`MAX_LIMIT`],
/// or a cursor this service did not sign for this query, is a `422`.
///
/// # Errors
///
/// `422` on a bad `limit` or `cursor`; otherwise DB query errors.
#[debug_handler]
async fn list(
    OriginalUri(uri): OriginalUri,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> Result<Response> {
    let page = CursorPage::new(crate::cursor_key::key(), limits(LIST_CAP), &uri)?;
    let rows = PathwayModel::list_paged(&ctx.db, page.limit() + 1, page.offset()).await?;
    // Whether more follow is decided on the stored rows, before the
    // record-level filter below drops any the caller may not read: a
    // page thinned by that filter must not end the walk.
    let (rows, more_follow) = page.split(rows);
    // A collection read is recorded against the nil `pid`: it disclosed
    // many records, not one, so attributing it to any single record would
    // corrupt that record's §164.528 accounting.
    disclosure::record_access(
        &ctx.db,
        uuid::Uuid::nil(),
        disclosure::action::LIST,
        caller.actor(),
        &access,
    )
    .await
    .map_err(audit_unavailable)?;
    let refs = readable_refs(&rows, &caller)?;
    Ok(with_next(&page, more_follow, refs))
}

/// Full-text name search: `GET /api/care-pathways/search?q=stroke`.
/// Backed by the Tantivy index (`crate::search`; `?fuzzy=true` for
/// edit-distance tolerance, `?phonetic=true` for Soundex, which takes
/// precedence over `fuzzy` when both are set) — spec §13 T-6's
/// full-text/fuzzy rollout is done; the plain-`ILIKE` search this
/// replaced is gone. Response is a `[PathwayRef]` array, paged by
/// `?limit=` (default [`SEARCH_CAP`]) and a signed `?cursor=`, with a
/// `Link: rel="next"` header while more hits follow; a missing or blank
/// `q` is a `400`; a bad `limit` or `cursor` is a `422`; an unavailable
/// index is `503`, never a disguised empty result.
///
/// # Errors
///
/// `400` when `q` is absent or whitespace-only; `422` on a bad page;
/// otherwise DB errors.
#[debug_handler]
async fn search(
    OriginalUri(uri): OriginalUri,
    Query(params): Query<SearchParams>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> Result<Response> {
    let q = params.q.unwrap_or_default();
    // Reject an absent/blank term rather than ILIKE-ing on `%%`.
    if q.trim().is_empty() {
        return bad_request("query parameter `q` is required");
    }
    let page = CursorPage::new(crate::cursor_key::key(), limits(SEARCH_CAP), &uri)?;
    // An unavailable index is reported, never disguised as "no matches":
    // an operator must be able to tell a broken index from an empty one.
    let Some(engine) = crate::search::engine() else {
        return Err(Error::CustomError(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorDetail::new("search_unavailable", "the search index is unavailable"),
        ));
    };
    let mode = if params.phonetic {
        crate::search::SearchMode::Phonetic
    } else if params.fuzzy {
        crate::search::SearchMode::Fuzzy
    } else {
        crate::search::SearchMode::Exact
    };
    let (pids, _index_total) = engine.search_page(
        q.trim(),
        mode,
        usize::try_from(page.limit() + 1).unwrap_or(usize::MAX),
        usize::try_from(page.offset()).unwrap_or(usize::MAX),
    )?;
    // Whether more follow is the index's answer, decided before the hits
    // resolve: a hit whose row has since been deleted is dropped from the
    // page (see `find_by_pids`), and a short page must not end the walk.
    let (pids, more_follow) = page.split(pids);
    let rows = PathwayModel::find_by_pids(&ctx.db, &parse_pids(&pids)).await?;
    disclosure::record_access(
        &ctx.db,
        uuid::Uuid::nil(),
        disclosure::action::SEARCH,
        caller.actor(),
        &access,
    )
    .await
    .map_err(audit_unavailable)?;
    let refs = readable_refs(&rows, &caller)?;
    Ok(with_next(&page, more_follow, refs))
}

/// Score a query against an explicit candidate list (no persistence).
///
/// `POST /api/care-pathways/match` — request body is a [`MatchRequest`];
/// response is the matcher engine's ranked results (`[index, MatchResult]`
/// pairs). Stateless: nothing is read from or written to the database.
///
/// # Errors
///
/// None beyond response serialization (the engine is infallible here).
#[debug_handler]
async fn match_against(Json(req): Json<MatchRequest>) -> Result<Response> {
    let engine = MatchingEngine::new(MatchConfig::default());
    let results = engine.rank(&req.query, &req.candidates);
    format::json(results)
}

/// Find stored care pathways that match the query above the threshold.
///
/// `POST /api/care-pathways/check-duplicates` — request body is a
/// [`CarePathway`] query; response is a score-sorted `[ScoredRef]` array.
/// Blocks on up to [`CHECK_DUPLICATES_CANDIDATE_LIMIT`] search-index
/// candidates rather than scanning the table (spec §13 T-6, landed);
/// an unavailable index is `503`, never a silent "no duplicates".
///
/// A candidate the caller's record-level ABAC policy denies reading is
/// **omitted**, same as [`readable_refs`] does for `list`/`search` (spec
/// CP-T2) — a duplicate check must not reveal a sensitive pathway's
/// existence to a caller who could not `GET` it directly.
///
/// # Errors
///
/// Propagates DB query and payload-parse errors.
#[debug_handler]
async fn check_duplicates(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(query): Json<CarePathway>,
) -> Result<Response> {
    let engine = MatchingEngine::new(MatchConfig::default());
    // Blocking, not scanning (spec §13 T-6, now landed): the index
    // supplies plausible candidates — fuzzy title, exact identifier and
    // phonetic routes — so a duplicate's reachability depends on how
    // similar it is rather than on how recently it was inserted. An
    // unavailable index is surfaced rather than silently answering "no
    // duplicates", which would let a caller create a duplicate believing
    // it had been checked.
    let Some(index) = crate::search::engine() else {
        return Err(Error::CustomError(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorDetail::new(
                "search_unavailable",
                "the search index is unavailable, so duplicates cannot be checked",
            ),
        ));
    };
    let pids = candidate_pids(&ctx.db, index, &query).await?;
    let rows = PathwayModel::find_by_pids(&ctx.db, &pids).await?;
    // The cached registry-wide value frequencies (match-evidence.md §7).
    let frequencies = crate::frequencies::current(&ctx.db).await;
    let mut hits: Vec<ScoredRef> = Vec::new();
    for row in &rows {
        // Each stored row is parsed back into a `CarePathway` and scored
        // against the query; only classified matches are surfaced.
        let candidate = row.to_pathway()?;
        let r = engine.match_care_pathways_with_frequencies(&query, &candidate, &*frequencies);
        if !r.is_match {
            continue;
        }
        let attrs = crate::auth::care_pathway_resource_attrs(&candidate);
        if crate::auth::authorize_record(&caller, authentication_verifier::Action::Read, &attrs)
            .is_err()
        {
            continue;
        }
        hits.push(ScoredRef {
            pid: row.pid.to_string(),
            name: row.name.clone(),
            score: r.score,
            confidence: format!("{:?}", r.confidence),
            is_match: r.is_match,
            evidence: r.evidence,
        });
    }
    // Best matches first. `f64` is only partially ordered, so NaN scores
    // (which the engine never emits) fall back to "equal" rather than panic.
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(CHECK_DUPLICATES_CANDIDATE_LIMIT);
    format::json(hits)
}

/// Merge a confirmed-duplicate pathway into a surviving (main) pathway:
/// union the duplicate's data into main, keep the duplicate's title as an
/// alternate name, soft-delete the duplicate, record the merge history,
/// and publish a `Merged` event (plus a `Deleted` for the duplicate).
///
/// `POST /api/care-pathways/merge` — request body is a [`MergeRequest`];
/// response is `{main_pid, duplicate_pid, main}` (the survivor's merged
/// payload). The pure folding logic lives in [`crate::merge::merge_pathways`]
/// and the writes in [`streaming::merge_and_emit`].
///
/// Both rows are locked before either is read, and the record-level
/// `destructive` decision is taken on each (UPD-2). The caller must also be
/// allowed to read both unmasked, since a merge copies one's content into
/// the other and answers with the result.
///
/// # Errors
///
/// `422` when `main_pid == duplicate_pid`; `404` when either pid is
/// unknown; `403` when either record's decision refuses; otherwise
/// DB/parse errors.
#[debug_handler]
async fn merge(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(req): Json<MergeRequest>,
) -> Result<Response> {
    // Reject self-merge up front: folding a record into itself is a no-op
    // that would still soft-delete the only copy.
    if is_self_merge(&req.main_pid, &req.duplicate_pid) {
        return Err(Error::CustomError(
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorDetail::new("validation", "main_pid and duplicate_pid must differ"),
        ));
    }
    // Both must exist and be active; either missing is a `404`.
    let (txn, main, duplicate) =
        PathwayModel::lock_pair(&ctx.db, &req.main_pid, &req.duplicate_pid)
            .await
            .map_err(super::model_not_found)?;
    for side in [&main, &duplicate] {
        let pathway = side.to_pathway()?;
        crate::auth::authorize_record(
            &caller,
            authentication_verifier::Action::Read,
            &crate::auth::care_pathway_resource_attrs(&pathway),
        )
        .map_err(record_rejection)?;
        crate::auth::authorize_record_write(
            &caller,
            authentication_verifier::Action::Destructive,
            &pathway,
        )
        .map_err(record_rejection)?;
    }
    let dup_pid = duplicate.pid;

    // Update the survivor, retire the duplicate and write the merge-history
    // row in one transaction, then the `Merged`/`Deleted` events and the
    // two audit entries (survivor "merged", duplicate "merged_into") under
    // the active transport.
    let merged = streaming::merge_and_emit(
        &ctx.db,
        txn,
        main,
        duplicate,
        req.reason.as_deref(),
        caller.actor(),
    )
    .await?;
    Metrics::global().care_pathway_merged_total.inc();

    format::json(serde_json::json!({
        "main_pid": merged.pid.to_string(),
        "duplicate_pid": dup_pid.to_string(),
        "main": merged.to_pathway()?,
    }))
}

/// How `caller` may read the pathway each of `pids` names: the obligations
/// its read carries, or `None` where the read is denied or the stored
/// payload does not parse. A deleted pathway is decided on the attributes
/// its row still holds. An enrolment (a journey link is audited and
/// published under one) is decided on its pathway, as `access` does. An id
/// that names neither has no entry.
///
/// # Errors
///
/// A DB error when the lookup fails.
async fn visibility_of(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    pids: &[uuid::Uuid],
) -> Result<std::collections::HashMap<uuid::Uuid, Option<Vec<String>>>> {
    let pathway_of: std::collections::HashMap<uuid::Uuid, uuid::Uuid> =
        crate::models::pathway_instances::Model::pathways_of(db, pids)
            .await?
            .into_iter()
            .collect();
    let decided_on: Vec<uuid::Uuid> = pids
        .iter()
        .map(|pid| pathway_of.get(pid).copied().unwrap_or(*pid))
        .collect();
    let decisions: std::collections::HashMap<uuid::Uuid, Option<Vec<String>>> =
        PathwayModel::find_by_pids_with_deleted(db, &decided_on)
            .await?
            .iter()
            .map(|model| {
                let decision = model
                    .to_pathway()
                    .ok()
                    .and_then(|record| crate::auth::read_visibility(caller, &record));
                (model.pid, decision)
            })
            .collect();
    Ok(pids
        .iter()
        .zip(&decided_on)
        .filter_map(|(pid, on)| Some((*pid, decisions.get(on)?.clone())))
        .collect())
}

/// The ids among `pids` whose stored payload `caller` must not be shown on
/// an audit or merge-history read: those of pathways it may read only
/// masked, or not at all ([`visibility_of`]). Empty when enforcement is
/// off.
///
/// Those rows carry whole payloads, so showing one would hand out what the
/// masked view hides (`agents/share/security.md` invariant 5). An id that
/// names no pathway (a bulk job) is decided as a read of no particular
/// pathway.
///
/// # Errors
///
/// A DB error when the lookup fails.
async fn withheld_payloads(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    pids: &[uuid::Uuid],
) -> Result<std::collections::HashSet<uuid::Uuid>> {
    if !crate::auth::require_auth() || pids.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    let unmasked = |decision: Option<&Vec<String>>| {
        decision.is_some_and(|obligations| !crate::auth::is_masked(obligations))
    };
    let seen = visibility_of(db, caller, pids).await?;
    let other = crate::auth::authorize_record(
        caller,
        authentication_verifier::Action::Read,
        &std::collections::BTreeMap::new(),
    )
    .ok();
    Ok(pids
        .iter()
        .copied()
        .filter(|pid| !unmasked(seen.get(pid).unwrap_or(&other).as_ref()))
        .collect())
}

/// Take the record-level decision `action` on whatever `uuid` names
/// (UPD-2), for the endpoints that answer for a deleted record or an
/// enrolment too: the pathway, deleted or not; for an enrolment, its
/// pathway; for any other id (a review decision, a bulk job), no particular
/// pathway. A no-op while enforcement is off.
///
/// # Errors
///
/// The refusal a `GET` of the record gives (`403` for a pathway, `404` for
/// an enrolment, whose existence is itself a disclosure); a DB error when the
/// lookup fails; or a stored payload that does not parse.
async fn authorize_named(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    action: authentication_verifier::Action,
    uuid: uuid::Uuid,
) -> Result<()> {
    if !crate::auth::require_auth() {
        return Ok(());
    }
    let enrolled_on = crate::models::pathway_instances::Model::pathways_of(db, &[uuid])
        .await?
        .first()
        .map(|(_, pathway)| *pathway);
    let attrs = match PathwayModel::find_by_pids_with_deleted(db, &[enrolled_on.unwrap_or(uuid)])
        .await?
        .first()
    {
        Some(model) => crate::auth::care_pathway_resource_attrs(&model.to_pathway()?),
        None => std::collections::BTreeMap::new(),
    };
    crate::auth::authorize_record(caller, action, &attrs)
        .map(|_| ())
        .map_err(|refusal| {
            if enrolled_on.is_some() && refusal.0 == StatusCode::FORBIDDEN {
                Error::NotFound
            } else {
                record_rejection(refusal)
            }
        })
}

/// Audit rows with `snapshot` `null` where [`withheld_payloads`] says so.
///
/// # Errors
///
/// A DB error when the lookup fails.
async fn without_withheld_snapshots(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    mut rows: Vec<AuditModel>,
) -> Result<Vec<AuditModel>> {
    let pids: Vec<uuid::Uuid> = rows.iter().map(|r| r.entity_pid).collect();
    let withheld = withheld_payloads(db, caller, &pids).await?;
    for row in &mut rows {
        if withheld.contains(&row.entity_pid) {
            row.snapshot = None;
        }
    }
    Ok(rows)
}

/// Recent merge-history records, newest first.
///
/// `GET /api/care-pathways/merges/recent` — capped at 100 rows.
/// `transferred` is `null` where the caller may not read either pathway
/// unmasked ([`withheld_payloads`]).
///
/// # Errors
///
/// Propagates DB query errors.
#[debug_handler]
async fn recent_merges(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let mut rows = MergeRecordModel::recent(&ctx.db, 100).await?;
    // `transferred` is the retired record's whole payload, and the
    // survivor now holds it too, so either being masked withholds it.
    let pids: Vec<uuid::Uuid> = rows
        .iter()
        .flat_map(|r| [r.main_pid, r.duplicate_pid])
        .collect();
    let withheld = withheld_payloads(&ctx.db, &caller, &pids).await?;
    for row in &mut rows {
        if withheld.contains(&row.main_pid) || withheld.contains(&row.duplicate_pid) {
            row.transferred = None;
        }
    }
    format::json(rows)
}

/// Recent audit-log entries across all care pathways.
///
/// `GET /api/care-pathways/audit/recent` — system-wide trail, newest
/// first, capped at 100 rows. `snapshot` is `null` where the caller may
/// not read the pathway unmasked ([`withheld_payloads`]).
///
/// # Errors
///
/// Propagates DB query errors.
#[debug_handler]
async fn recent_audit(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let rows = AuditModel::recent(&ctx.db, 100).await?;
    format::json(without_withheld_snapshots(&ctx.db, &caller, rows).await?)
}

/// Audit trail for a single care pathway.
///
/// `GET /api/care-pathways/{pid}/audit` — every audit row for one pathway,
/// newest first, `snapshot` `null` where the caller may not read the
/// pathway unmasked. A `pid` that is not a UUID is a `400`. A caller who
/// may not read the pathway, deleted or not, gets the refusal
/// `GET /{pid}` gives rather than the rows (UPD-2).
///
/// # Errors
///
/// `400` when `pid` is not a valid UUID; `403` when the caller may not
/// read the pathway; otherwise DB query errors.
#[debug_handler]
async fn entity_audit(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    // Audit rows key on the UUID `entity_pid`, so a non-UUID path segment
    // can never match — reject it as a `400` rather than scanning.
    let Ok(uuid) = uuid::Uuid::parse_str(&pid) else {
        return bad_request("invalid pid");
    };
    authorize_named(
        &ctx.db,
        &caller,
        authentication_verifier::Action::Read,
        uuid,
    )
    .await?;
    let rows = AuditModel::for_entity(&ctx.db, uuid).await?;
    format::json(without_withheld_snapshots(&ctx.db, &caller, rows).await?)
}

/// Accounting of disclosures for one care pathway (HIPAA §164.528).
///
/// `GET /api/care-pathways/{pid}/audit/disclosures` — every audit row for
/// this record that was classified as an outward **disclosure** rather
/// than an internal access, newest first. Ordinary accesses are excluded;
/// that distinction is the entire point of the accounting.
///
/// An empty array has two very different meanings — nothing was disclosed,
/// or read-auditing was never switched on — so the response says which,
/// rather than letting a reader assume the flattering one.
///
/// Takes the same decision as [`entity_audit`], and withholds `snapshot`
/// the same way.
///
/// # Errors
///
/// `400` when `pid` is not a valid UUID; `403` when the caller may not
/// read the pathway; otherwise DB query errors.
#[debug_handler]
async fn entity_disclosures(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let Ok(uuid) = uuid::Uuid::parse_str(&pid) else {
        return bad_request("invalid pid");
    };
    authorize_named(
        &ctx.db,
        &caller,
        authentication_verifier::Action::Read,
        uuid,
    )
    .await?;
    let rows = AuditModel::disclosures_for_entity(&ctx.db, uuid).await?;
    let rows = without_withheld_snapshots(&ctx.db, &caller, rows).await?;
    format::json(serde_json::json!({
        "pid": pid,
        "read_auditing_enabled": crate::compliance::audit_reads(),
        "count": rows.len(),
        "caveat": if crate::compliance::audit_reads() {
            "complete for the period read-auditing has been enabled"
        } else {
            "INCOMPLETE — CARE_PATHWAY_AUDIT_READS is off, so read disclosures are not \
             being recorded; only disclosure-flagged mutations appear here"
        },
        "disclosures": rows,
    }))
}

/// Erase a care pathway under GDPR Art. 17.
///
/// `POST /api/care-pathways/{pid}/erase` — replaces the payload with a
/// tombstone, retires the record, destroys the payload snapshots of every
/// merge that names it and the content of every audit row about it, takes
/// its name out of the event stream, and appends a chained `erased`
/// accountability row. The audit hash chain
/// keeps verifying, because redaction preserves each row's stored hash and
/// linkage (see [`crate::compliance::erasure`]).
///
/// This is **not** the soft delete. `DELETE /{pid}` retires a record and
/// keeps its data; this destroys the data and is irreversible — which is
/// why it is a **destructive** action under ABAC
/// (`auth::DESTRUCTIVE_POST_SUFFIXES`) and requires `access=admin`. The
/// record-level `destructive` decision is taken on the locked row, live or
/// deleted (UPD-2).
///
/// **A merged record is not erased with it.** `also_held_by` in the answer
/// names every record this one was merged with that still holds its own
/// content; the erasure is complete only once each has been erased too.
///
/// Idempotent, and complete for a record that is already soft-deleted or
/// merged away, whose row still holds its payload: the subject's right
/// does not lapse when the record is retired.
///
/// # Errors
///
/// `400` when `pid` is not a valid UUID; `403` when the policy denies the
/// erasure or masks the record for the caller; otherwise any DB error, the
/// lookup's included.
#[debug_handler]
async fn erase(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    access: AccessContext,
) -> Result<Response> {
    let Ok(uuid) = uuid::Uuid::parse_str(&pid) else {
        return bad_request("invalid pid");
    };
    // Before the transaction, which may hold the pool's one connection:
    // the id may name an enrolment, whose history belongs to its pathway.
    // A pathway itself is decided again below, on its locked row.
    authorize_named(
        &ctx.db,
        &caller,
        authentication_verifier::Action::Destructive,
        uuid,
    )
    .await?;
    // One transaction for every step, so a failure part-way leaves the
    // record exactly as it was rather than half erased (tombstoned, or
    // redacted with no `erased` row saying why). On an early return the
    // transaction drops and rolls back; the chained `erased` row is
    // inside it, so it commits only with the erasure it records.
    let mut txn = ctx.db.begin().await?;
    // Deleted rows included: a soft-deleted or merged-away record still
    // holds its payload. A failed lookup is an error, not a missing
    // record, or an outage would answer "erased" with the payload still
    // there.
    let outcome = match PathwayModel::find_for_erasure(&mut txn, uuid).await? {
        Some(model) => {
            if crate::auth::require_auth() {
                crate::auth::authorize_record_write(
                    &caller,
                    authentication_verifier::Action::Destructive,
                    &model.to_pathway()?,
                )
                .map_err(record_rejection)?;
            }
            erasure::erase(&mut txn, model, caller.actor(), &access).await?
        }
        // Never held here: still sweep whatever names the pid.
        None => erasure::erase_audit_only(&mut txn, uuid, caller.actor(), &access).await?,
    };
    let mut named =
        crate::models::pathway_instances::Model::pids_for_pathway(&mut txn, uuid).await?;
    named.push(uuid);
    txn.commit().await?;
    // The in-memory stream keeps the name too, and has no transaction.
    streaming::rename_recent(&named, erasure::TOMBSTONE_NAME);
    // The index holds its own copy of the name and the searchable
    // payload, so the erased content must leave it too. After the commit,
    // as for soft delete: the database is the source of truth, and a
    // failed removal is logged and repaired by `search_reindex`, which
    // indexes only live rows.
    streaming::deindex_best_effort(uuid).await;
    Metrics::global().care_pathway_deleted_total.inc();
    format::json(outcome)
}

/// `events` as `caller` may see them (UPD-2): one about a pathway it may
/// not read is left out, and one about a pathway masked for it keeps its
/// kind and id but not the name. An enrolment's link event is decided on
/// its pathway ([`visibility_of`]). One that names no stored pathway is left
/// out, because no decision can be made on it. All of them while
/// enforcement is off.
///
/// # Errors
///
/// A DB error when the lookup fails.
async fn visible_events(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    events: Vec<streaming::EventView>,
) -> Result<Vec<streaming::EventView>> {
    if !crate::auth::require_auth() || events.is_empty() {
        return Ok(events);
    }
    let pid_of = |event: &streaming::EventView| uuid::Uuid::parse_str(&event.pid).ok();
    let pids: Vec<uuid::Uuid> = events.iter().filter_map(pid_of).collect();
    let seen = visibility_of(db, caller, &pids).await?;
    Ok(events
        .into_iter()
        .filter_map(|mut event| {
            let obligations = seen.get(&pid_of(&event)?)?.as_ref()?;
            if crate::auth::is_masked(obligations) {
                event.name.clear();
            }
            Some(event)
        })
        .collect())
}

/// Recent events from the active event transport.
///
/// `GET /api/care-pathways/events/recent` — the last 100
/// [`streaming::EventView`]s, served from the process-local ring buffer
/// (`memory`, not durable across restarts) or the `event_outbox` table
/// (`outbox`). The wire shape is identical either way. An event about a
/// pathway the caller may not read is left out ([`visible_events`]).
///
/// # Errors
///
/// Propagates the outbox query error under the `outbox` transport
/// (`memory` never errors).
#[debug_handler]
async fn recent_events(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let events = streaming::recent_events(&ctx.db, 100).await?;
    format::json(visible_events(&ctx.db, &caller, events).await?)
}

/// Echo the verified claims of the bearer token — `401` when the token is
/// missing or fails verification. Proves peer JWT verification against
/// the auth-service JWKS end to end (spec §13 T-7).
///
/// `GET /api/care-pathways/whoami` — the [`AuthUser`] extractor performs
/// the verification, so the handler is reached only with valid [`Claims`];
/// the `401` is produced by the extractor's rejection before this runs.
///
/// # Errors
///
/// `401` (via the extractor) when the bearer token is absent or invalid.
#[debug_handler]
async fn whoami(AuthUser(claims): AuthUser) -> Result<Response> {
    format::json(claims)
}

/// Build the `/api/care-pathways` route table (CRUD + match +
/// check-duplicates + audit / event endpoints).
///
/// axa matches routes most-specific-first, so the fixed sub-paths
/// (`/search`, `/match`, `/merge`, …) are registered before the `/{pid}`
/// catch-alls to avoid the parameter route shadowing them.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/care-pathways")
        .add("/", post(create))
        .add("/", get(list))
        .add("/search", get(search))
        .add("/match", post(match_against))
        .add("/check-duplicates", post(check_duplicates))
        .add("/merge", post(merge))
        .add("/merges/recent", get(recent_merges))
        .add("/whoami", get(whoami))
        .add("/audit/recent", get(recent_audit))
        .add("/events/recent", get(recent_events))
        .add("/{pid}", get(get_one))
        .add("/{pid}", put(update))
        .add("/{pid}", delete(remove))
        .add("/{pid}/masked", get(get_masked))
        .add("/{pid}/export", get(get_export))
        .add("/{pid}/audit", get(entity_audit))
        .add("/{pid}/audit/disclosures", get(entity_disclosures))
        .add("/{pid}/erase", post(erase))
}

/// DB-free controller-level tests. These exercise [`validate`] and the
/// scan-cap constant directly (no `AppContext`/database), so they run on
/// the default `cargo test` and pin the validation→status contract that
/// the DB-gated request tests assert end to end.
#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the OQ-1 / T-2 decision: blank-name validation failure is
    /// `422 Unprocessable Entity` (family convention), not `400`.
    /// Runs without a database, so the pin holds on default `cargo test`.
    #[test]
    fn blank_name_validation_returns_422() {
        for name in ["", "   ", "\t\n"] {
            let err = validate(&CarePathway::new(name)).expect_err("blank name must fail");
            match err {
                Error::CustomError(status, _) => {
                    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
                }
                other => panic!("expected CustomError(422), got {other:?}"),
            }
        }
    }

    /// The 422 must survive axa's error-to-response conversion.
    #[test]
    fn blank_name_validation_response_status_is_422() {
        let err = validate(&CarePathway::new("")).expect_err("blank name must fail");
        let response = err.into_response();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    /// A well-formed payload (non-blank name, no codes) validates `Ok`.
    #[test]
    fn non_blank_name_passes_validation() {
        assert!(validate(&CarePathway::new("Acute Stroke Care Pathway")).is_ok());
    }

    /// A malformed clinical code (here, an ICD-10 code that is not
    /// well-formed) is a validation failure surfaced as `422`, the same
    /// status as a blank name. Runs without a database.
    #[test]
    fn malformed_condition_code_returns_422() {
        use care_pathway_matcher::{CodeSystem, ConditionCode};
        let pathway = CarePathway {
            condition_codes: vec![ConditionCode {
                system: CodeSystem::Icd10,
                code: "not-a-code".to_string(),
            }],
            ..CarePathway::new("Acute Stroke Care Pathway")
        };
        let err = validate(&pathway).expect_err("malformed code must fail");
        assert_eq!(
            err.into_response().status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    /// The self-merge guard (spec §6.8) is a pure equal-pid check that
    /// runs without a database: equal pids fold a record into itself and
    /// must be rejected, while distinct pids are allowed through to the
    /// DB-backed `404`/merge path. This pins the `422` self-merge contract
    /// on the default `cargo test`; the request-level
    /// `merge_with_equal_pids_is_422` only runs behind `--ignored`.
    #[test]
    fn is_self_merge_detects_equal_pids() {
        let pid = "00000000-0000-4000-8000-000000000000";
        assert!(is_self_merge(pid, pid), "equal pids are a self-merge");
        let lower = "0c4f1e2a-9b7d-4c3e-8a5f-1d2e3f4a5b6c";
        for respelled in [lower.to_uppercase(), lower.replace('-', "")] {
            assert!(is_self_merge(lower, &respelled), "{respelled}");
        }
        assert!(is_self_merge("nope", "nope"), "equal bad ids stay a 422");
        assert!(!is_self_merge("nope", lower));
        assert!(
            !is_self_merge(pid, "11111111-1111-4111-8111-111111111111"),
            "distinct pids are not a self-merge"
        );
    }

    /// Pins the documented `check-duplicates` in-memory scan cap. The
    /// handler must pass this named const to `list` (not a magic
    /// number) and WARN when the scan reaches it (spec §13 T-6).
    #[test]
    fn check_duplicates_scan_cap_is_the_documented_value() {
        assert_eq!(CHECK_DUPLICATES_SCAN_CAP, 1000);
    }

    /// Pins the documented list / search caps (spec §6.2). The DB-gated
    /// request suite exercises the caps end-to-end behind `#[ignore]`, but
    /// a regression in the constant value itself must fail the default,
    /// DB-free `cargo test` — so assert the constants directly here.
    #[test]
    fn list_and_search_caps_are_the_documented_values() {
        assert_eq!(LIST_CAP, 100, "spec §6.2: list caps at 100");
        assert_eq!(SEARCH_CAP, 50, "spec §6.2: search caps at 50");
    }

    /// This crate's bounds: no `limit` is the default, a `limit` up to
    /// [`MAX_LIMIT`] is taken, and anything else is refused, never clamped.
    #[test]
    fn a_page_takes_its_limit_or_refuses_it() {
        let page = |query: &str| {
            let uri = format!("/api/care-pathways{query}").parse().unwrap();
            CursorPage::new(crate::cursor_key::key(), limits(LIST_CAP), &uri)
        };
        assert_eq!(page("").unwrap().limit(), LIST_CAP);
        assert_eq!(
            page(&format!("?limit={MAX_LIMIT}")).unwrap().limit(),
            MAX_LIMIT
        );
        for refused in [
            "?limit=0",
            "?limit=lots",
            &format!("?limit={}", MAX_LIMIT + 1),
        ] {
            assert!(page(refused).is_err(), "{refused}");
        }
    }

    /// A cursor this service did not sign, such as a caller's own offset
    /// in disguise, is refused rather than read.
    #[test]
    fn an_unsigned_cursor_is_refused() {
        let uri = "/api/care-pathways?cursor=AQAAAAAAAAAK".parse().unwrap();
        assert!(CursorPage::new(crate::cursor_key::key(), limits(LIST_CAP), &uri).is_err());
    }

    /// The next link is only sent while more rows follow.
    #[test]
    fn the_next_link_follows_more() {
        let uri = "/api/care-pathways/search?q=stroke&limit=2"
            .parse()
            .unwrap();
        let page = CursorPage::new(crate::cursor_key::key(), limits(SEARCH_CAP), &uri).unwrap();
        let more = with_next(&page, true, vec!["a", "b"]);
        let link = more.headers()["link"].to_str().unwrap();
        assert!(
            link.starts_with("</api/care-pathways/search?q=stroke&limit=2&cursor="),
            "{link}"
        );
        assert!(
            with_next(&page, false, vec!["a"])
                .headers()
                .get("link")
                .is_none()
        );
    }
}
