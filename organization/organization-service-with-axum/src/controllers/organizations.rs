//! Organization CRUD + matching endpoints.
//!
//! The API DTO is `organization_matcher::Organization` itself — the
//! service stores it verbatim (as JSON) and matches with the canonical
//! `organization-matcher` engine, so there is no separate model or
//! adapter to drift.

use axa::cursor_pagination::{CursorLimits, CursorPage};
use axa::error::ErrorDetail;
use axa::extract::{Json, Path, Query};
use axa::prelude::*;
use axum::extract::OriginalUri;
use axum::http::StatusCode;
use organization_matcher::{
    Evidence, MatchConfig, MatchResult, MatchStrength, MatchingEngine, Organization,
};
use serde::{Deserialize, Serialize};

use crate::auth::{AuthUser, MaybeAuthUser};
use crate::metrics::Metrics;
use crate::models::ModelError;
use crate::models::audit_logs::Model as AuditModel;
use crate::models::merge_records::Model as MergeRecordModel;
use crate::models::organizations::Model as OrgModel;
use crate::streaming;

/// Lightweight response shape: a stored organization reduced to its
/// public id and name. Returned by create/update/list/search so callers
/// get a stable handle without the full payload.
#[derive(Debug, Serialize)]
struct OrgRef {
    /// The organization's public id (UUID, as a string).
    pid: String,
    /// The organization's denormalised name.
    name: String,
}

impl OrgRef {
    /// Project a stored [`OrgModel`] row down to its `{pid, name}` ref.
    fn of(m: &OrgModel) -> Self {
        Self {
            pid: m.pid.to_string(),
            name: m.name.clone(),
        }
    }
}

/// Request body for `POST /match`: a query plus an explicit candidate
/// list to rank it against (stateless — nothing is persisted).
#[derive(Debug, Deserialize)]
struct MatchRequest {
    /// The organization to score against each candidate.
    query: Organization,
    /// The candidate organizations to rank.
    candidates: Vec<Organization>,
}

/// Request body for `POST /merge`: which duplicate folds into which
/// survivor, plus an optional reason.
#[derive(Debug, Deserialize)]
struct MergeRequest {
    /// The surviving organization's public id.
    main_pid: String,
    /// The duplicate to merge in and soft-delete.
    duplicate_pid: String,
    /// Optional operator-supplied reason, recorded in the merge history.
    #[serde(default)]
    reason: Option<String>,
}

/// A duplicate-check hit: a stored organization that matched the query,
/// with its score and classification. Returned by `check-duplicates`.
#[derive(Debug, Serialize)]
struct ScoredRef {
    /// The matched organization's public id.
    pid: String,
    /// The matched organization's name.
    name: String,
    /// The match score in `[0.0, 1.0]` (higher is more similar).
    score: f64,
    /// The confidence band (matcher's `Confidence` enum, `Debug`-rendered).
    confidence: String,
    /// Whether the score cleared the match threshold.
    is_match: bool,
    /// How much the compared data proves, beside `score`
    /// (`agents/share/match-evidence.md`): component names and bits
    /// only, never field values.
    evidence: Evidence,
}

// ─── Record-level read visibility on collection reads (ORG-T2) ──────────

/// What a collection read may show of one organization, from its
/// record-level read decision ([`crate::auth::read_visibility`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visibility {
    /// The caller may not read it: omit it, so it cannot be inferred.
    Hidden,
    /// An allow carrying the `mask` obligation: the masked view.
    Masked,
    /// An allow with no `mask` obligation: the whole record.
    Full,
}

impl Visibility {
    /// The visibility a record-level decision grants: a denial
    /// (`None`) hides, a `mask` obligation masks, any other allow shows.
    fn of(decision: Option<&[String]>) -> Self {
        match decision {
            None => Self::Hidden,
            Some(obligations) if crate::auth::is_masked(obligations) => Self::Masked,
            Some(_) => Self::Full,
        }
    }

    /// The caller's visibility of `org`. Always [`Self::Full`] while
    /// `ORGANIZATION_REQUIRE_AUTH` is off.
    fn for_caller(caller: &MaybeAuthUser, org: &Organization) -> Self {
        Self::of(crate::auth::read_visibility(caller, org).as_deref())
    }
}

/// The caller's visibility of a stored row. A row whose payload no longer
/// decodes is hidden while enforcement is on, since no policy can be
/// evaluated on it, and shown while it is off, as before.
fn row_visibility(caller: &MaybeAuthUser, row: &OrgModel) -> Visibility {
    if !crate::auth::require_auth() {
        return Visibility::Full;
    }
    row.to_org().map_or(Visibility::Hidden, |org| {
        Visibility::for_caller(caller, &org)
    })
}

/// Evidence reduced to its aggregate for a masked record: the bits,
/// the number of fields compared and the strength stay; the per-term
/// listing and the contradictions, which name the components that agreed
/// or conflicted (a fiscal identifier among them), go. As case-service
/// does.
fn redact_evidence(evidence: &Evidence) -> Evidence {
    Evidence {
        weight_bits: evidence.weight_bits,
        fields_compared: evidence.fields_compared,
        contradictions: Vec::new(),
        strength: evidence.strength,
        components: Vec::new(),
    }
}

/// The stored review rows as wire items, with each item's two
/// organizations judged by `visibility`: an item naming one the caller
/// may not read is left out, so its id is not disclosed, and an item
/// naming a masked one keeps only its evidence's aggregate.
fn visible_review_items(
    rows: &[crate::models::review_queue::ReviewQueueRow],
    visibility: impl Fn(uuid::Uuid) -> Visibility,
) -> Vec<ReviewQueueItem> {
    rows.iter()
        .filter_map(|row| {
            let (a, b) = (visibility(row.record_id_a), visibility(row.record_id_b));
            if a == Visibility::Hidden || b == Visibility::Hidden {
                return None;
            }
            let mut item = review_row_to_item(row);
            if a == Visibility::Masked || b == Visibility::Masked {
                item.evidence = item.evidence.as_ref().map(redact_evidence);
            }
            Some(item)
        })
        .collect()
}

/// [`visible_review_items`] for rows whose organizations are not loaded
/// yet: one batch fetch of every organization they name, skipped while
/// enforcement is off. A record that no longer exists (merged away,
/// deleted) is hidden, since nothing can show the caller may read it.
async fn visible_review_items_from_db(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    rows: &[crate::models::review_queue::ReviewQueueRow],
) -> Result<Vec<ReviewQueueItem>> {
    if !crate::auth::require_auth() {
        return Ok(rows.iter().map(review_row_to_item).collect());
    }
    let pids: Vec<uuid::Uuid> = rows
        .iter()
        .flat_map(|r| [r.record_id_a, r.record_id_b])
        .collect();
    let seen: std::collections::HashMap<uuid::Uuid, Visibility> = OrgModel::find_by_pids(db, &pids)
        .await?
        .iter()
        .map(|row| (row.pid, row_visibility(caller, row)))
        .collect();
    Ok(visible_review_items(rows, |pid| {
        seen.get(&pid).copied().unwrap_or(Visibility::Hidden)
    }))
}

/// Validate an incoming `Organization` payload.
///
/// Family convention: validation failures are `422 Unprocessable
/// Entity` (axa's `bad_request` is reserved for malformed requests).
/// Delegates to [`crate::validation::problems`], which collects the blank
/// `name` rule, the non-blank `identifiers[i].value` rule, and the SEC-M1
/// input-size caps, and joins every problem into one response so the
/// operator sees them all at once.
///
/// # Errors
///
/// `Error::CustomError(422)` when the payload has any validation problem.
fn validate(org: &Organization) -> Result<()> {
    let problems = crate::validation::problems(org);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::CustomError(
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorDetail::new("unprocessable_entity", problems.join("; ")),
        ))
    }
}

/// Map model-layer errors to HTTP errors: an unknown `pid` is `404
/// Not Found` (axa's default mapping for `ModelError::EntityNotFound`
/// is a 500, which would break the spec'd `404` contract).
fn http_err(err: ModelError) -> Error {
    match err {
        ModelError::EntityNotFound => Error::NotFound,
        other => other.into(),
    }
}

/// A refused record-level decision as the HTTP error it carries.
fn record_rejection((status, message): (StatusCode, String)) -> Error {
    Error::CustomError(status, ErrorDetail::new("forbidden", &message))
}

/// Create an organization.
///
/// `POST /api/organizations`. Body: an `Organization`. Runs real-time
/// duplicate detection first (ORG-T3, `agents/share/dataflow.md`'s
/// Create Flow): a likely-duplicate candidate makes this a `409`
/// carrying the candidate [`ScoredRef`]s (in `ErrorDetail.errors`)
/// rather than creating the row — `check-duplicates`/`deduplicate` stay
/// available as separate, explicit calls, but a caller can no longer
/// skip the check entirely by simply never making one. An **unavailable
/// search index degrades to "no duplicates found"** here, unlike
/// `check_duplicates`'s hard `503`: blocking every organization from
/// being created over an unrelated search-index hiccup would be a far
/// larger availability regression than refusing one explicit check
/// (mirrors person-service's `check_duplicates_internal`, which returns
/// an empty candidate list on a search failure rather than propagating
/// it). On success returns `200` with an `OrgRef` (`{pid, name}`); a
/// blank name is `422`. Writes an audit row and publishes a `Created`
/// event (both best-effort, stamped with the caller `actor` when a
/// token was presented).
#[debug_handler]
async fn create(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(org): Json<Organization>,
) -> Result<Response> {
    validate(&org)?;
    if let Some(index) = crate::search::engine() {
        let candidates = score_against_index(&ctx, &caller, index, &org).await?;
        if !candidates.is_empty() {
            return Err(Error::CustomError(
                StatusCode::CONFLICT,
                ErrorDetail {
                    code: Some("duplicate_detected".to_string()),
                    detail: Some(
                        "potential duplicate organizations found; review matches before creating"
                            .to_string(),
                    ),
                    errors: serde_json::to_value(&candidates).ok(),
                },
            ));
        }
    }
    // Write + `Created` event, atomic under the active transport (memory
    // ring buffer, or one transaction spanning the row + `event_outbox`).
    let model = streaming::create_and_emit(&ctx.db, &org, caller.actor()).await?;
    Metrics::global().organization_created_total.inc();
    // Audit is written by `streaming::create_and_emit` (atomic under outbox).
    format::json(OrgRef::of(&model))
}

/// Fetch an organization by public id.
///
/// `GET /api/organizations/{pid}`. Returns `200` with the stored
/// `Organization` payload, or `404` when the pid is unknown (or
/// soft-deleted, or malformed — all map to not-found via [`http_err`]).
///
/// Runs the **record-level** ABAC pass once the record is loaded, so a
/// policy can decide on this organization rather than on the endpoint.
/// An allow carrying the `mask` obligation returns the redacted view
/// ([`crate::privacy::mask_organization`]) — that is how a deployment
/// grants a partial read without a second endpoint. No-op while
/// `ORGANIZATION_REQUIRE_AUTH` is off.
#[debug_handler]
async fn get_one(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let model = OrgModel::find_by_pid(&ctx.db, &pid)
        .await
        .map_err(http_err)?;
    let org = model.to_org()?;
    let obligations = crate::auth::authorize_record(
        &caller,
        authentication_verifier::Action::Read,
        &crate::auth::organization_resource_attrs(&org),
    )
    .map_err(record_rejection)?;
    if crate::auth::is_masked(&obligations) {
        return format::json(crate::privacy::mask_organization(&org));
    }
    format::json(org)
}

/// The masked view of an organization.
///
/// `GET /api/organizations/{pid}/masked`. Returns `200` with the record
/// redacted per [`crate::privacy::mask_organization`] — telephone,
/// email, street line, and fiscal identifiers — regardless of the
/// caller's policy. `404` for an unknown pid, and the refusal `GET /{pid}`
/// gives to a caller who may not read the record (UPD-2).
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
    let model = OrgModel::find_by_pid(&ctx.db, &pid)
        .await
        .map_err(http_err)?;
    let org = model.to_org()?;
    crate::auth::authorize_record(
        &caller,
        authentication_verifier::Action::Read,
        &crate::auth::organization_resource_attrs(&org),
    )
    .map_err(record_rejection)?;
    format::json(crate::privacy::mask_organization(&org))
}

/// GDPR right-of-access export for one organization.
///
/// `GET /api/organizations/{pid}/export`. Returns `200` with the
/// envelope from [`crate::privacy::export_organization`]; `404` for an
/// unknown pid.
///
/// **Every export is audited**, including a masked one: a bulk read of
/// personal data is itself a compliance event
/// (`agents/share/bulk-import-export.md` §8), and this is the
/// single-subject case of that machinery. The audit row is written
/// before the response so a failure to record it cannot be traded for a
/// silent disclosure.
///
/// A caller the policy would mask gets a **masked** export, and the
/// envelope says so — an access request answered with redactions must
/// not look like a complete answer.
#[debug_handler]
async fn get_export(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let model = OrgModel::find_by_pid(&ctx.db, &pid)
        .await
        .map_err(http_err)?;
    let org = model.to_org()?;
    let obligations = crate::auth::authorize_record(
        &caller,
        authentication_verifier::Action::Read,
        &crate::auth::organization_resource_attrs(&org),
    )
    .map_err(record_rejection)?;
    let masked = crate::auth::is_masked(&obligations);

    AuditModel::record(
        &ctx.db,
        model.pid,
        "exported",
        caller.actor(),
        Some(serde_json::json!({ "masked": masked })),
    )
    .await?;

    format::json(crate::privacy::export_organization(
        &org,
        &model.pid.to_string(),
        masked,
    ))
}

/// Replace an organization's payload.
///
/// `PUT /api/organizations/{pid}`. Body: a full `Organization` (replace,
/// not patch). Returns `200` with an `OrgRef`; `422` for a blank name,
/// `404` for an unknown pid. Audits and publishes an `Updated` event.
///
/// The record-level `write` decision is taken on the **stored**
/// organization, read under the row lock the write then holds (UPD-2):
/// `403` when the policy denies it, or masks the record for the caller.
#[debug_handler]
async fn update(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(org): Json<Organization>,
) -> Result<Response> {
    validate(&org)?;
    let (txn, model) = OrgModel::lock(&ctx.db, &pid).await.map_err(http_err)?;
    crate::auth::authorize_record_write(
        &caller,
        authentication_verifier::Action::Write,
        &model.to_org()?,
    )
    .map_err(record_rejection)?;
    // Replace + `Updated` event, atomic under the active transport.
    let updated = streaming::update_and_emit(&ctx.db, txn, model, &org, caller.actor()).await?;
    Metrics::global().organization_updated_total.inc();
    // Audit is written by `streaming::update_and_emit` (atomic under outbox).
    format::json(OrgRef::of(&updated))
}

/// Soft-delete an organization.
///
/// `DELETE /api/organizations/{pid}`. Marks the row inactive and stamps
/// `deleted_at` (the row is retained for audit). Returns `200` with an
/// empty JSON body; `404` for an unknown pid, one already deleted
/// included. Audits and publishes a `Deleted` event. The name is captured
/// before delete so the event still carries a label. The record-level
/// `delete` decision is taken on the locked row, as [`update`] does.
#[debug_handler]
async fn remove(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let (txn, model) = OrgModel::lock(&ctx.db, &pid).await.map_err(http_err)?;
    crate::auth::authorize_record_write(
        &caller,
        authentication_verifier::Action::Delete,
        &model.to_org()?,
    )
    .map_err(record_rejection)?;
    // Soft-delete + `Deleted` event + audit, atomic under the active
    // transport (audit is written by `streaming::delete_and_emit`).
    streaming::delete_and_emit(&ctx.db, txn, model, caller.actor()).await?;
    Metrics::global().organization_deleted_total.inc();
    format::empty_json()
}

/// List active organizations, one page at a time.
///
/// `GET /api/organizations[?limit=&cursor=]`. Returns `200` with an
/// array of `OrgRef`, newest first, soft-deleted rows excluded, and a
/// `Link: rel="next"` header while more rows follow
/// (`agents/share/restful.md`). Omitting `limit` returns the first
/// [`LIST_DEFAULT_LIMIT`] rows. A `limit` above [`MAX_LIMIT`], or a
/// cursor this service did not sign for this query, is a `422`.
///
/// With `ORGANIZATION_REQUIRE_AUTH` on, a row the caller may not read is
/// left out (ORG-T2). Whether more follow is decided first, so a page
/// shortened by concealment does not end the walk. A `mask` obligation
/// changes nothing here: an `OrgRef` carries only the pid and name, which
/// the masked view keeps.
#[debug_handler]
async fn list(
    OriginalUri(uri): OriginalUri,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let page = CursorPage::new(crate::cursor_key::key(), limits(LIST_DEFAULT_LIMIT), &uri)?;
    let rows = OrgModel::list_paged(&ctx.db, page.limit() + 1, page.offset()).await?;
    let (rows, more_follow) = page.split(rows);
    let refs: Vec<OrgRef> = rows
        .iter()
        .filter(|row| row_visibility(&caller, row) != Visibility::Hidden)
        .map(OrgRef::of)
        .collect();
    Ok(with_next(&page, more_follow, refs))
}

// ─── Pagination (agents/share/restful.md) ───────────────────────────────

/// Default page size for `GET /api/organizations` — the cap this
/// endpoint applied before pagination existed, so omitting `limit`
/// returns exactly what it always did.
pub const LIST_DEFAULT_LIMIT: u64 = 100;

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

/// Score a query against an explicit candidate list (no persistence).
///
/// `POST /api/organizations/match`. Body: a [`MatchRequest`]. Returns
/// `200` with the engine's ranked results. Stateless: it touches neither
/// the database nor the index, so it is a pure scoring utility.
#[debug_handler]
async fn match_against(Json(req): Json<MatchRequest>) -> Result<Response> {
    let engine = MatchingEngine::new(MatchConfig::default());
    let results = engine.rank(&req.query, &req.candidates);
    format::json(results)
}

/// Maximum number of stored organizations scanned per **batch
/// deduplication** request.
///
/// `deduplicate` scores every unordered pair, so it necessarily loads
/// rows in bulk; the cap bounds the request's memory and its quadratic
/// pair count. Hitting it is logged at `WARN`, because pairs beyond the
/// cap are silently missed. (`check-duplicates`, which scores one query
/// against the store, no longer scans at all — it blocks on the search
/// index instead; see [`CHECK_DUPLICATES_CANDIDATE_LIMIT`].)
pub const CHECK_DUPLICATES_SCAN_CAP: u64 = 1000;

/// Maximum number of **blocked candidates** `check-duplicates` scores a
/// query against.
///
/// The search index supplies these — fuzzy name, exact identifier, and
/// phonetic routes ([`crate::search::SearchEngine::candidates`]) — so
/// this is a bound on how many *plausible* records are scored, not on
/// how much of the table is read. That is the difference that removes
/// the old scale cliff: with a full scan, record 1001 was unreachable no
/// matter how obvious a duplicate it was; with blocking, reachability
/// depends on similarity rather than on insertion order.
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
    query: &Organization,
) -> crate::search::Result<Vec<uuid::Uuid>> {
    let hits = index.candidates(query, CHECK_DUPLICATES_CANDIDATE_LIMIT)?;
    let mut pids = parse_pids(&hits);
    if hits.len() < CHECK_DUPLICATES_CANDIDATE_LIMIT {
        return Ok(pids);
    }
    match OrgModel::pids_with_name(db, &query.name, SAME_NAME_MAX).await {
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

/// Score `query` against `index`'s **blocked** candidates (up to
/// [`CHECK_DUPLICATES_CANDIDATE_LIMIT`]) and return every match, highest
/// score first. `partial_cmp` returns `None` only on NaN scores; those
/// are treated as equal so the sort stays total and never panics.
///
/// Shared by [`check_duplicates`] (the explicit endpoint) and [`create`]
/// (real-time detection, ORG-T3) — each decides separately what an
/// **unavailable index** means for its own call, which is why that
/// check is not folded into this helper: `check_duplicates` refuses
/// (`503`), while `create` degrades to "no duplicates found" (see
/// `create`'s own doc comment for why).
///
/// With `ORGANIZATION_REQUIRE_AUTH` on, a candidate the caller may not
/// read is dropped before scoring, so it never appears, never counts, and
/// never turns a create into a `409`; a masked candidate's evidence keeps
/// only its aggregate (ORG-T2).
async fn score_against_index(
    ctx: &AppContext,
    caller: &MaybeAuthUser,
    index: &crate::search::SearchEngine,
    query: &Organization,
) -> Result<Vec<ScoredRef>> {
    let engine = MatchingEngine::new(MatchConfig::default());
    let pids = candidate_pids(&ctx.db, index, query).await?;
    let rows = OrgModel::find_by_pids(&ctx.db, &pids).await?;
    // The cached value-frequency table (match-evidence.md §7); a common
    // name proves less than a rare one.
    let freqs = crate::frequencies::current(&ctx.db).await;
    let mut hits: Vec<ScoredRef> = Vec::new();
    for row in &rows {
        let candidate = row.to_org()?;
        let visibility = Visibility::for_caller(caller, &candidate);
        if visibility == Visibility::Hidden {
            continue;
        }
        let r = engine.match_organizations_with_frequencies(query, &candidate, &*freqs);
        if r.is_match {
            hits.push(ScoredRef {
                pid: row.pid.to_string(),
                name: row.name.clone(),
                score: r.score,
                confidence: format!("{:?}", r.confidence),
                is_match: r.is_match,
                evidence: if visibility == Visibility::Masked {
                    redact_evidence(&r.evidence)
                } else {
                    r.evidence
                },
            });
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(CHECK_DUPLICATES_CANDIDATE_LIMIT);
    Ok(hits)
}

/// Find stored organizations that match the query above the threshold.
///
/// `POST /api/organizations/check-duplicates`. Body: an `Organization`.
/// Retrieves up to [`CHECK_DUPLICATES_CANDIDATE_LIMIT`] blocked
/// candidates from the search index, scores each against the query with
/// the matcher, and returns `200` with the matching [`ScoredRef`]s
/// sorted by descending score.
#[debug_handler]
async fn check_duplicates(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(query): Json<Organization>,
) -> Result<Response> {
    // Blocking, not scanning. An unavailable index is surfaced rather
    // than silently answering "no duplicates" — that answer would let a
    // caller create a duplicate believing it had been checked.
    let Some(index) = crate::search::engine() else {
        return Err(Error::CustomError(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorDetail::new(
                "search_unavailable",
                "the search index is unavailable, so duplicates cannot be checked",
            ),
        ));
    };
    format::json(score_against_index(&ctx, &caller, index, &query).await?)
}

// ─── Batch deduplication + stored review queue ──────────────────────────────

/// Review disposition of one queued duplicate pair, in the family's
/// lowercase wire tokens (matching person/worker/place/thing).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum ReviewStatus {
    /// Awaiting manual review.
    Pending,
    /// Confirmed as a duplicate — ready for merge.
    Confirmed,
    /// Rejected — not a duplicate.
    Rejected,
    /// Marked for automatic merge: `score >= auto_merge_threshold` and
    /// the evidence is `Proven` ([`review_status_for`]). Nothing is
    /// merged by the scan itself.
    AutoMerged,
}

/// The status a freshly scanned pair is queued with
/// (`agents/share/match-evidence.md` §4).
///
/// `automerged` only when the request named an `auto_merge_threshold`,
/// the score clears it, **and** the evidence strength is `Proven`. A
/// `Consistent` pair (alike, but short of proof — e.g. two records that
/// agree only on a name) and a `Contradicted` one (a conflicting
/// identifier under one scheme) are `pending`, whatever their score.
fn review_status_for(result: &MatchResult, auto_merge_threshold: Option<f64>) -> ReviewStatus {
    match auto_merge_threshold {
        Some(t) if result.score >= t && result.evidence.strength == MatchStrength::Proven => {
            ReviewStatus::AutoMerged
        }
        _ => ReviewStatus::Pending,
    }
}

/// The lowercase wire token for a review status.
fn review_status_token(status: ReviewStatus) -> &'static str {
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

/// One stored review-queue item, in the family's person/worker shape
/// (`detection_method` included) so the front-ends render one queue.
#[derive(Debug, Serialize)]
struct ReviewQueueItem {
    /// Stable review-item id (survives re-scans).
    id: String,
    /// First organization in the candidate pair (public id).
    organization_id_a: String,
    /// Second organization in the candidate pair (public id).
    organization_id_b: String,
    /// Overall match score for the pair, in `[0.0, 1.0]`.
    match_score: f64,
    /// Confidence band label (matcher's `Confidence`, lowercased).
    match_quality: String,
    /// How the pair was detected (`batch_deduplication` here).
    detection_method: String,
    /// Per-component score breakdown, as stored at detection time
    /// (ORG-T1) — the matcher's own `MatchBreakdown`, JSON-encoded.
    /// `None` for a row queued before this field was populated.
    score_breakdown: Option<serde_json::Value>,
    /// Current review state.
    status: ReviewStatus,
    /// How the pair was first surfaced (`operator` / `import` /
    /// `matcher_suggested`; BLK-5).
    provenance: String,
    /// The matcher's match evidence for the pair, as stored at detection
    /// time (`agents/share/match-evidence.md`). `None` for a row queued
    /// before the column existed.
    evidence: Option<Evidence>,
    /// Reviewer identity recorded by the decision endpoint, if decided.
    reviewed_by: Option<String>,
    /// When the pair was first queued.
    created_at: chrono::DateTime<chrono::Utc>,
    /// When the decision was recorded, if decided.
    reviewed_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Map a stored review-queue row onto the wire item shape.
fn review_row_to_item(row: &crate::models::review_queue::ReviewQueueRow) -> ReviewQueueItem {
    ReviewQueueItem {
        id: row.id.to_string(),
        organization_id_a: row.record_id_a.to_string(),
        organization_id_b: row.record_id_b.to_string(),
        match_score: row.match_score,
        match_quality: row.match_quality.clone(),
        detection_method: row.detection_method.clone(),
        score_breakdown: row.score_breakdown.clone(),
        status: parse_review_status(&row.status),
        provenance: row.provenance.clone(),
        evidence: stored_evidence(row.evidence.as_ref()),
        reviewed_by: row.reviewed_by.clone(),
        created_at: row.created_at,
        reviewed_at: row.reviewed_at,
    }
}

/// Decode a stored `evidence` column. `NULL` (a row queued before the
/// column existed) and JSON that no longer decodes both read as `None`.
fn stored_evidence(value: Option<&serde_json::Value>) -> Option<Evidence> {
    value
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

/// Request body for the batch scan. With no `threshold` the matcher's
/// own `is_match` verdict decides; with one, `score >= threshold` does.
#[derive(Debug, Default, Deserialize)]
struct BatchDeduplicationRequest {
    /// Optional score threshold overriding the matcher's verdict.
    #[serde(default)]
    threshold: Option<f64>,
    /// Optional score at or above which a **`Proven`** pair is marked
    /// `automerged` (`agents/share/match-evidence.md` §4). Absent, no
    /// pair is marked, as before. `Consistent` and `Contradicted` pairs
    /// stay `pending` at any score.
    #[serde(default)]
    auto_merge_threshold: Option<f64>,
    /// Most records scanned as probes by this request, 1 to
    /// [`CHECK_DUPLICATES_SCAN_CAP`] (the default).
    #[serde(default)]
    limit: Option<u64>,
    /// Continue after this record: the previous response's `next_after`.
    #[serde(default)]
    after: Option<uuid::Uuid>,
}

/// Response for the batch scan, in the family's report shape.
#[derive(Debug, Serialize)]
struct BatchDeduplicationResponse {
    /// Number of organizations scanned.
    organizations_scanned: usize,
    /// Every active record was loaded as a scan probe; `false` means some
    /// were left out.
    all_records_scanned: bool,
    /// Every pair of active records was scored.
    all_pairs_compared: bool,
    /// Pass as `after` to scan the records this request did not reach;
    /// absent when none are left.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_after: Option<uuid::Uuid>,
    /// Number of duplicate pairs found (stored rows reported).
    duplicates_found: usize,
    /// Stored pairs currently marked `automerged` (only `Proven` pairs
    /// at or above the request's `auto_merge_threshold`).
    auto_merged: usize,
    /// Number of stored pairs currently `pending` review.
    queued_for_review: usize,
    /// The stored candidate pairs (stable ids across re-scans).
    review_items: Vec<ReviewQueueItem>,
}

/// A `422` saying `why`.
fn unprocessable(why: &str) -> Error {
    Error::CustomError(
        StatusCode::UNPROCESSABLE_ENTITY,
        ErrorDetail::new("unprocessable_entity", why),
    )
}

/// A `503`: duplicates cannot be looked for without the search index.
fn search_unavailable() -> Error {
    Error::CustomError(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorDetail::new(
            "search_unavailable",
            "the search index is unavailable, so duplicates cannot be checked",
        ),
    )
}

/// Scan the stored organizations and queue likely duplicates.
///
/// `POST /api/organizations/deduplicate` (a destructive-classed POST
/// under ABAC, like merge). Takes up to `limit` active records, newest
/// first, from `after`. Every pair among them is scored, and when the
/// registry holds more than these, each is also scored against its blocked
/// candidates elsewhere (as `check-duplicates`), so every record is
/// reached over successive calls (AUD-M22). Hits are **persisted** in the
/// stored `review_queue` (normalized-pair upsert: re-scans refresh scores,
/// decided rows keep their decision, ids stay stable). The response reports
/// the STORED rows. Does not merge anything.
#[allow(clippy::too_many_lines)] // linear scan + persist + report walk
#[debug_handler]
async fn deduplicate(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(req): Json<BatchDeduplicationRequest>,
) -> Result<Response> {
    let limit = req.limit.unwrap_or(CHECK_DUPLICATES_SCAN_CAP);
    if limit == 0 || limit > CHECK_DUPLICATES_SCAN_CAP {
        return Err(unprocessable(&format!(
            "limit must be from 1 to {CHECK_DUPLICATES_SCAN_CAP}"
        )));
    }
    let before = match req.after {
        None => None,
        Some(pid) => Some(
            OrgModel::id_of(&ctx.db, pid)
                .await?
                .ok_or_else(|| unprocessable("after names no organization"))?,
        ),
    };
    let engine = MatchingEngine::new(MatchConfig::default());
    // One more than the scan takes, to tell whether any are left.
    let mut rows = OrgModel::list_before(&ctx.db, before, limit + 1).await?;
    let more = rows.len() as u64 > limit;
    rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    let next_after = if more {
        rows.last().map(|row| row.pid)
    } else {
        None
    };
    let all_records_scanned = before.is_none() && !more;
    let mut orgs: Vec<(uuid::Uuid, Organization)> = rows
        .iter()
        .map(|row| Ok((row.pid, row.to_org()?)))
        .collect::<Result<_>>()?;
    let scanned = orgs.len();
    // With records outside this page, find each probe's likely duplicates
    // among them through the search index.
    let mut outside: Vec<(usize, uuid::Uuid)> = Vec::new();
    if !all_records_scanned {
        let index = crate::search::engine().ok_or_else(search_unavailable)?;
        let page: std::collections::HashSet<uuid::Uuid> =
            orgs.iter().map(|(pid, _)| *pid).collect();
        for (i, (_, org)) in orgs.iter().enumerate() {
            let pids = candidate_pids(&ctx.db, index, org)
                .await
                .map_err(|_| search_unavailable())?;
            outside.extend(
                pids.into_iter()
                    .filter(|pid| !page.contains(pid))
                    .map(|pid| (i, pid)),
            );
            tokio::task::yield_now().await;
        }
    }
    let wanted: Vec<uuid::Uuid> = outside
        .iter()
        .map(|(_, pid)| *pid)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut at = std::collections::HashMap::new();
    for chunk in wanted.chunks(1_000) {
        for row in OrgModel::find_by_pids(&ctx.db, chunk).await? {
            at.insert(row.pid, orgs.len());
            orgs.push((row.pid, row.to_org()?));
        }
    }
    // Value frequencies counted over the records this scan loaded
    // (match-evidence.md §7); below the population floor, none.
    let freqs = crate::frequencies::from_records(orgs.iter().map(|(_, o)| o));
    // Upper-triangular over the page, so each unordered pair is scored once
    // and no record is compared with itself; then the pairs reaching out.
    let within = (0..scanned).flat_map(|i| (i + 1..scanned).map(move |j| (i, j)));
    let reaching = outside
        .iter()
        .filter_map(|(i, pid)| at.get(pid).map(|j| (*i, *j)));
    let mut new_items = Vec::new();
    for (i, j) in within.chain(reaching) {
        let r = engine.match_organizations_with_frequencies(&orgs[i].1, &orgs[j].1, &freqs);
        let is_dup = req.threshold.map_or(r.is_match, |t| r.score >= t);
        if is_dup {
            new_items.push(crate::models::review_queue::NewReviewItem {
                record_id_a: orgs[i].0,
                record_id_b: orgs[j].0,
                match_score: r.score,
                match_quality: format!("{:?}", r.confidence).to_lowercase(),
                detection_method: "batch_deduplication".to_string(),
                // ORG-T1: the column existed and was read back as
                // `None` unconditionally; store the real breakdown
                // so a re-fetch of the queue doesn't need a second
                // `/match` call to explain the score.
                score_breakdown: serde_json::to_value(&r.breakdown).ok(),
                status: review_status_token(review_status_for(&r, req.auto_merge_threshold))
                    .to_string(),
                provenance: "operator".to_string(),
                evidence: serde_json::to_value(&r.evidence).ok(),
            });
        }
    }
    let stored = crate::models::review_queue::upsert(&ctx.db, &new_items).await?;
    // ORG-T2: every pair is stored, but the response shows only what the
    // caller may read, and the counts below are counted from that.
    let seen: std::collections::HashMap<uuid::Uuid, Visibility> = orgs
        .iter()
        .map(|(pid, org)| (*pid, Visibility::for_caller(&caller, org)))
        .collect();
    let review_items = visible_review_items(&stored, |pid| {
        seen.get(&pid).copied().unwrap_or(Visibility::Hidden)
    });
    let queued_for_review = review_items
        .iter()
        .filter(|i| i.status == ReviewStatus::Pending)
        .count();
    let auto_merged = review_items
        .iter()
        .filter(|i| i.status == ReviewStatus::AutoMerged)
        .count();
    format::json(BatchDeduplicationResponse {
        organizations_scanned: scanned,
        all_records_scanned,
        // Every pair is scored only when one page held every record.
        all_pairs_compared: all_records_scanned,
        next_after,
        duplicates_found: review_items.len(),
        auto_merged,
        queued_for_review,
        review_items,
    })
}

/// Query parameters for the review-queue list endpoint. The page,
/// `limit` and `cursor`, is read from the URI by [`CursorPage::new`], and
/// ignored here.
#[derive(Debug, Deserialize)]
struct ReviewQueueListQuery {
    /// Optional status-token filter (`pending` / `confirmed` /
    /// `rejected` / `automerged`).
    status: Option<String>,
}

/// Response for the review-queue list endpoint.
#[derive(Debug, Serialize)]
struct ReviewQueueListResponse {
    /// The stored review-queue items on this page (newest first).
    items: Vec<ReviewQueueItem>,
    /// Number of items on this page, not in the queue: whether more
    /// follow is the `Link: rel="next"` header's answer.
    total: usize,
}

/// List the stored deduplication review queue (newest first).
///
/// `GET /api/organizations/review-queue[?status=&limit=&cursor=]`, one
/// page at a time by signed cursor like `GET /api/organizations`: a
/// `Link: rel="next"` header while more rows follow, and a `422` for a
/// `limit` above [`MAX_LIMIT`], a cursor this service did not sign, or an
/// unknown status token.
#[debug_handler]
async fn get_review_queue(
    OriginalUri(uri): OriginalUri,
    Query(query): Query<ReviewQueueListQuery>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    if let Some(status) = query.status.as_deref()
        && !matches!(status, "pending" | "confirmed" | "rejected" | "automerged")
    {
        return Err(Error::CustomError(
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorDetail::new(
                "unprocessable_entity",
                format!("unknown review status `{status}`"),
            ),
        ));
    }
    let page = CursorPage::new(crate::cursor_key::key(), limits(LIST_DEFAULT_LIMIT), &uri)?;
    let rows = crate::models::review_queue::list(
        &ctx.db,
        query.status.as_deref(),
        page.offset(),
        page.limit() + 1,
    )
    .await?;
    let (rows, more_follow) = page.split(rows);
    // ORG-T2: an item naming an organization the caller may not read is
    // left out, after `more` was decided; `total` counts what is shown.
    let items = visible_review_items_from_db(&ctx.db, &caller, &rows).await?;
    let total = items.len();
    let mut response = Json(ReviewQueueListResponse { items, total }).into_response();
    if more_follow && let Some(link) = page.next_link() {
        response
            .headers_mut()
            .insert(axum::http::header::LINK, link);
    }
    Ok(response)
}

/// One operator verdict for a `pending` review item.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum ReviewDecision {
    /// Confirm the pair as a duplicate (ready for merge).
    Confirmed,
    /// Reject the pair (not a duplicate).
    Rejected,
}

/// Request body for the review-decision endpoint.
#[derive(Debug, Deserialize)]
struct ReviewDecisionRequest {
    /// The verdict (`confirmed` or `rejected`).
    status: ReviewDecision,
}

/// Whether `caller` may decide the pair `row` names (UPD-2). A no-op while
/// enforcement is off.
///
/// # Errors
///
/// `404` where the review queue would not list the item to this caller (an
/// organization it may not read, or one that no longer exists), so a
/// refusal tells it nothing the list hides; `403` where it may not write
/// one of the two.
async fn authorize_review(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    row: &crate::models::review_queue::ReviewQueueRow,
) -> Result<()> {
    if !crate::auth::require_auth() {
        return Ok(());
    }
    let pair = OrgModel::find_by_pids(db, &[row.record_id_a, row.record_id_b]).await?;
    if pair.len() < 2
        || pair
            .iter()
            .any(|side| row_visibility(caller, side) == Visibility::Hidden)
    {
        return Err(Error::NotFound);
    }
    for side in &pair {
        crate::auth::authorize_record_write(
            caller,
            authentication_verifier::Action::Write,
            &side.to_org()?,
        )
        .map_err(record_rejection)?;
    }
    Ok(())
}

/// Decide one `pending` review item (`confirmed` or `rejected`).
///
/// `POST /api/organizations/review-queue/{id}/decision`. The transition
/// guard is first-writer-wins in SQL: only a `pending` item can be
/// decided; an already-decided item is `422`, an unknown id `404`.
/// The reviewer identity is the verified bearer `sub` when present, and
/// each decision writes a `review_decision` audit row. The caller must be
/// allowed to read and write both organizations ([`authorize_review`]).
#[debug_handler]
async fn review_decision(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Path(id): Path<uuid::Uuid>,
    Json(req): Json<ReviewDecisionRequest>,
) -> Result<Response> {
    let token = review_status_token(match req.status {
        ReviewDecision::Confirmed => ReviewStatus::Confirmed,
        ReviewDecision::Rejected => ReviewStatus::Rejected,
    });
    let row = crate::models::review_queue::find(&ctx.db, id)
        .await?
        .ok_or(Error::NotFound)?;
    authorize_review(&ctx.db, &caller, &row).await?;
    let reviewed_by = caller.0.as_ref().map(|c| c.sub.clone());
    match crate::models::review_queue::decide(&ctx.db, id, token, reviewed_by.as_deref()).await? {
        crate::models::review_queue::DecideOutcome::Decided(row) => {
            // A decision is a review-state mutation: record it on the
            // audit trail (best-effort, same posture as CRUD audits).
            if let Err(err) = AuditModel::record(
                &ctx.db,
                id,
                "review_decision",
                reviewed_by.as_deref(),
                Some(serde_json::json!({ "status": token })),
            )
            .await
            {
                tracing::warn!("review-decision audit write failed: {err}");
            }
            format::json(review_row_to_item(&row))
        }
        crate::models::review_queue::DecideOutcome::NotFound => Err(Error::NotFound),
        crate::models::review_queue::DecideOutcome::AlreadyDecided(current) => {
            Err(Error::CustomError(
                StatusCode::UNPROCESSABLE_ENTITY,
                ErrorDetail::new(
                    "unprocessable_entity",
                    format!("item is `{current}`; only `pending` items can be decided"),
                ),
            ))
        }
    }
}

/// Query string for the search endpoint: the `q` term, the optional
/// retrieval-mode flags. The page, `limit` and `cursor`, is read from the
/// URI by [`CursorPage::new`], and ignored here.
#[derive(Debug, Deserialize)]
struct SearchParams {
    /// The full-text query.
    q: Option<String>,
    /// Typo-tolerant retrieval (Levenshtein distance ≤ 2) instead of
    /// exact term matching.
    #[serde(default)]
    fuzzy: bool,
    /// Phonetic (Soundex) retrieval — names that *sound* alike.
    #[serde(default)]
    phonetic: bool,
}

/// Default page size for `GET /search` — the cap this endpoint applied
/// before pagination, so omitting `limit` returns what it always did.
pub const SEARCH_DEFAULT_LIMIT: u64 = 50;

/// Full-text search: `GET /api/organizations/search?q=acme[&fuzzy][&phonetic]`.
///
/// Tantivy-backed (spec §13): tokenised full-text over name, legal name,
/// alternate names, identifier values, keywords, address, and URL, with
/// `fuzzy=true` for typo tolerance and `phonetic=true` for Soundex.
/// Returns `200` with up to [`SEARCH_LIMIT`] `OrgRef`s, ranked by
/// relevance. A missing or blank `q` is `400` — an empty search would
/// match everything, which is treated as a malformed request.
///
/// Hits are resolved against Postgres, which is the source of truth, so
/// an index entry for a deleted record cannot surface here.
#[debug_handler]
async fn search(
    OriginalUri(uri): OriginalUri,
    Query(params): Query<SearchParams>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    let q = params.q.clone().unwrap_or_default();
    let q = q.trim();
    if q.is_empty() {
        return bad_request("query parameter `q` is required");
    }
    let page = CursorPage::new(crate::cursor_key::key(), limits(SEARCH_DEFAULT_LIMIT), &uri)?;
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
    let (pids, _total) = engine.search_page(
        q,
        mode,
        usize::try_from(page.limit() + 1).unwrap_or(usize::MAX),
        usize::try_from(page.offset()).unwrap_or(usize::MAX),
    )?;
    // Whether more follow is the index's answer, decided before the hits
    // resolve: a hit whose row has since been deleted is dropped from the
    // page (see `find_by_pids`), and a short page must not end the walk.
    let (pids, more_follow) = page.split(pids);
    let rows = OrgModel::find_by_pids(&ctx.db, &parse_pids(&pids)).await?;
    // ORG-T2: a hit the caller may not read is left out, after `more`
    // was decided, like a hit whose row was deleted.
    let refs: Vec<OrgRef> = rows
        .iter()
        .filter(|row| row_visibility(&caller, row) != Visibility::Hidden)
        .map(OrgRef::of)
        .collect();
    Ok(with_next(&page, more_follow, refs))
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
///
/// `pub(crate)` (ORG-T5) so `controllers::fhir::search` can reuse it
/// rather than duplicating the same UUID-parse-and-warn logic.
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

/// Whether a merge names one record as both sides. Compared as UUIDs, as
/// the lookup reads them, because one UUID has many spellings (upper case,
/// no hyphens) and a string comparison would let such a pair through to
/// retire its own survivor. A value that is not a UUID is compared as
/// written; the lookup then refuses it.
fn is_self_merge(main_pid: &str, duplicate_pid: &str) -> bool {
    match (
        uuid::Uuid::parse_str(main_pid),
        uuid::Uuid::parse_str(duplicate_pid),
    ) {
        (Ok(main), Ok(duplicate)) => main == duplicate,
        _ => main_pid == duplicate_pid,
    }
}

/// Merge a confirmed-duplicate organization into a surviving (main)
/// organization: union the duplicate's data into main, keep the
/// duplicate's name as an alternate name, soft-delete the duplicate,
/// record the merge history, and publish a `Merged` event (plus a
/// `Deleted` for the duplicate).
///
/// `POST /api/organizations/merge`. Body: a [`MergeRequest`]. Returns
/// `200` with `{main_pid, duplicate_pid, main}`; `422` when the two pids
/// are equal (self-merge); `404` when either pid is unknown. The pure
/// fold lives in [`crate::merge::merge_orgs`], and the writes in
/// [`streaming::merge_and_emit`].
///
/// Both rows are locked before either is read, and the record-level
/// `destructive` decision is taken on each (UPD-2). The caller must also be
/// allowed to read both unmasked, since a merge copies one's content into
/// the other and answers with the result.
#[debug_handler]
async fn merge(
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    Json(req): Json<MergeRequest>,
) -> Result<Response> {
    if is_self_merge(&req.main_pid, &req.duplicate_pid) {
        return Err(Error::CustomError(
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorDetail::new("validation", "main_pid and duplicate_pid must differ"),
        ));
    }
    let (txn, main, duplicate) = OrgModel::lock_pair(&ctx.db, &req.main_pid, &req.duplicate_pid)
        .await
        .map_err(http_err)?;
    for side in [&main, &duplicate] {
        let org = side.to_org()?;
        crate::auth::authorize_record(
            &caller,
            authentication_verifier::Action::Read,
            &crate::auth::organization_resource_attrs(&org),
        )
        .map_err(record_rejection)?;
        crate::auth::authorize_record_write(
            &caller,
            authentication_verifier::Action::Destructive,
            &org,
        )
        .map_err(record_rejection)?;
    }
    let dup_pid = duplicate.pid;

    // Update survivor + soft-delete duplicate + merge-history row in one
    // transaction, then the `Merged`/`Deleted` events and the audit rows
    // (survivor "merged", duplicate "merged_into") under the active
    // transport.
    let merged = streaming::merge_and_emit(
        &ctx.db,
        txn,
        main,
        duplicate,
        req.reason.as_deref(),
        caller.actor(),
    )
    .await?;
    Metrics::global().organization_merged_total.inc();

    format::json(serde_json::json!({
        "main_pid": merged.pid.to_string(),
        "duplicate_pid": dup_pid.to_string(),
        "main": merged.to_org()?,
    }))
}

/// The ids among `pids` whose stored payload `caller` must not be shown on
/// an audit or merge-history read: those of organizations it may read only
/// masked, or not at all. Empty when enforcement is off.
///
/// Those rows carry whole payloads, so showing one would hand out what the
/// masked view hides (`agents/share/security.md` invariant 5). A deleted
/// organization is decided on the attributes its row still holds. An id with
/// no organization row (a bulk job) is decided as a read of no particular
/// organization.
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
    let unmasked = |decision: Option<Vec<String>>| {
        decision.is_some_and(|obligations| !crate::auth::is_masked(&obligations))
    };
    let shown: std::collections::HashMap<uuid::Uuid, bool> =
        OrgModel::find_by_pids_with_deleted(db, pids)
            .await?
            .iter()
            .map(|model| {
                let decision = model
                    .to_org()
                    .ok()
                    .and_then(|record| crate::auth::read_visibility(caller, &record));
                (model.pid, unmasked(decision))
            })
            .collect();
    let other = unmasked(
        crate::auth::authorize_record(
            caller,
            authentication_verifier::Action::Read,
            &std::collections::BTreeMap::new(),
        )
        .ok(),
    );
    Ok(pids
        .iter()
        .copied()
        .filter(|pid| !shown.get(pid).copied().unwrap_or(other))
        .collect())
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
/// `GET /api/organizations/merges/recent`. Returns `200` with up to 100
/// `merge_records` rows (newest first); `transferred` is `null` where the
/// caller may not read either organization unmasked.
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

/// Echo the verified claims of the bearer token — `401` when the token is
/// missing or fails verification. Proves peer JWT verification against
/// the auth-service JWKS end to end (spec §13 T-9).
///
/// `GET /api/organizations/whoami`. The [`AuthUser`] extractor enforces a
/// valid token (its rejection is the `401`), so reaching the body means
/// the caller is authenticated; returns `200` with the claims.
#[debug_handler]
async fn whoami(AuthUser(claims): AuthUser) -> Result<Response> {
    format::json(claims)
}

/// Recent audit-log entries across all organizations.
///
/// `GET /api/organizations/audit/recent`. Returns `200` with up to 100
/// `audit_logs` rows (newest first); `snapshot` is `null` where the caller
/// may not read the organization unmasked.
#[debug_handler]
async fn recent_audit(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let rows = AuditModel::recent(&ctx.db, 100).await?;
    format::json(without_withheld_snapshots(&ctx.db, &caller, rows).await?)
}

/// Audit trail for a single organization.
///
/// `GET /api/organizations/{pid}/audit`. Returns `200` with that
/// organization's audit rows (newest first), `snapshot` `null` where the
/// caller may not read it unmasked; `400` when the path `pid` is not a
/// valid UUID. A caller who may not read the organization, deleted or not,
/// gets the refusal `GET /{pid}` gives rather than the rows (UPD-2).
#[debug_handler]
async fn entity_audit(
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
) -> Result<Response> {
    // Validate the pid shape here so a typo is a clear 400, not an empty
    // result that looks like "no audit history".
    let Ok(uuid) = uuid::Uuid::parse_str(&pid) else {
        return bad_request("invalid pid");
    };
    if crate::auth::require_auth() {
        // A deleted organization is decided on the attributes its row still
        // holds; an id with no row (a review decision, a bulk job), as a
        // read of no particular organization.
        let attrs = match OrgModel::find_by_pids_with_deleted(&ctx.db, &[uuid])
            .await?
            .first()
        {
            Some(model) => crate::auth::organization_resource_attrs(&model.to_org()?),
            None => std::collections::BTreeMap::new(),
        };
        crate::auth::authorize_record(&caller, authentication_verifier::Action::Read, &attrs)
            .map_err(record_rejection)?;
    }
    let rows = AuditModel::for_entity(&ctx.db, uuid).await?;
    format::json(without_withheld_snapshots(&ctx.db, &caller, rows).await?)
}

/// `events` as `caller` may see them (UPD-2): one about an organization it
/// may not read is left out, and one about an organization masked for it
/// keeps its kind and id but not the name. A deleted organization is
/// decided on the attributes its row still holds. One with no row, or
/// whose payload does not parse, is left out, because no decision can be
/// made on it. All of them while enforcement is off.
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
    let seen: std::collections::HashMap<uuid::Uuid, Visibility> =
        OrgModel::find_by_pids_with_deleted(db, &pids)
            .await?
            .iter()
            .map(|row| (row.pid, row_visibility(caller, row)))
            .collect();
    Ok(events
        .into_iter()
        .filter_map(|mut event| {
            match pid_of(&event).and_then(|pid| seen.get(&pid)) {
                None | Some(Visibility::Hidden) => return None,
                Some(Visibility::Masked) => event.name.clear(),
                Some(Visibility::Full) => {}
            }
            Some(event)
        })
        .collect())
}

/// Recent events from the active event transport.
///
/// `GET /api/organizations/events/recent`. Returns `200` with up to 100
/// `EventView`s (`{kind, pid, name, seq}`). Under the `memory` transport
/// these come from the process-wide ring buffer (no DB, not durable);
/// under `outbox` they are the most recent `event_outbox` rows. The wire
/// shape is identical either way. An event about an organization the
/// caller may not read is left out ([`visible_events`]).
#[debug_handler]
async fn recent_events(State(ctx): State<AppContext>, caller: MaybeAuthUser) -> Result<Response> {
    let events = streaming::recent_events(&ctx.db, 100).await?;
    format::json(visible_events(&ctx.db, &caller, events).await?)
}

/// All organization routes, mounted under `/api/organizations`: CRUD,
/// name search, matching, duplicate-check, and audit / event endpoints.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/organizations")
        // Literal sub-paths (`/search`, `/merge`, `/whoami`, …) are added
        // before the `/{pid}` captures so they are not shadowed by the
        // dynamic segment.
        .add("/", post(create))
        .add("/", get(list))
        .add("/search", get(search))
        .add("/match", post(match_against))
        .add("/check-duplicates", post(check_duplicates))
        .add("/deduplicate", post(deduplicate))
        .add("/review-queue", get(get_review_queue))
        .add("/review-queue/{id}/decision", post(review_decision))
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
}

/// DB-free unit pins for the controller's pure helpers (validation +
/// the scan-cap constant). The request-level behaviour is exercised by
/// the Postgres-gated suite in `tests/requests/organizations.rs`.
#[cfg(test)]
mod tests {
    use super::*;

    /// ORG-T2: a denial hides, a `mask` obligation masks, any other allow
    /// shows the whole record.
    #[test]
    fn visibility_follows_the_record_level_decision() {
        assert_eq!(Visibility::of(None), Visibility::Hidden);
        assert_eq!(Visibility::of(Some(&[])), Visibility::Full);
        assert_eq!(
            Visibility::of(Some(&["audit".to_string()])),
            Visibility::Full
        );
        assert_eq!(
            Visibility::of(Some(&["audit".to_string(), "mask".to_string()])),
            Visibility::Masked
        );
        // A group this service does not have, and a malformed one, mask
        // everything rather than nothing.
        for obligation in ["mask:contacts", "mask:"] {
            assert_eq!(
                Visibility::of(Some(&[obligation.to_string()])),
                Visibility::Masked,
                "{obligation}"
            );
        }
    }

    /// One stored review row naming `a` and `b`, with per-term evidence.
    fn review_row(a: uuid::Uuid, b: uuid::Uuid) -> crate::models::review_queue::ReviewQueueRow {
        let evidence = Evidence {
            weight_bits: 12.5,
            fields_compared: 2,
            components: vec![organization_matcher::ComponentBits {
                component: "identifier:vat".to_string(),
                bits: 12.5,
                correlated: false,
                frequency_adjusted: false,
            }],
            ..Evidence::default()
        };
        crate::models::review_queue::ReviewQueueRow {
            id: uuid::Uuid::new_v4(),
            record_id_a: a,
            record_id_b: b,
            match_score: 0.9,
            match_quality: "probable".to_string(),
            detection_method: "batch_deduplication".to_string(),
            score_breakdown: None,
            status: "pending".to_string(),
            provenance: "operator".to_string(),
            evidence: serde_json::to_value(&evidence).ok(),
            reviewed_by: None,
            created_at: chrono::Utc::now(),
            reviewed_at: None,
        }
    }

    /// ORG-T2: a review item naming a hidden organization is left out, so
    /// its id is not disclosed; one naming a masked organization keeps
    /// only its evidence's aggregate; one naming two readable ones is
    /// whole.
    #[test]
    fn review_items_hide_and_mask_by_visibility() {
        let (full, masked, hidden) = (
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
        );
        let other = uuid::Uuid::new_v4();
        let rows = vec![
            review_row(full, other),
            review_row(masked, other),
            review_row(hidden, other),
        ];
        let items = visible_review_items(&rows, |pid| {
            if pid == hidden {
                Visibility::Hidden
            } else if pid == masked {
                Visibility::Masked
            } else {
                Visibility::Full
            }
        });
        assert_eq!(items.len(), 2, "the hidden pair is left out");
        assert!(
            items
                .iter()
                .all(|i| i.organization_id_a != hidden.to_string()
                    && i.organization_id_b != hidden.to_string())
        );
        let whole = items
            .iter()
            .find(|i| i.organization_id_a == full.to_string())
            .unwrap();
        assert_eq!(whole.evidence.as_ref().unwrap().components.len(), 1);
        let reduced = items
            .iter()
            .find(|i| i.organization_id_a == masked.to_string())
            .unwrap();
        let e = reduced.evidence.as_ref().unwrap();
        assert!(
            e.components.is_empty(),
            "a masked pair loses its per-term listing"
        );
        assert!(
            (e.weight_bits - 12.5).abs() < f64::EPSILON,
            "but keeps its bits"
        );
    }

    /// DB-free pin: blank-name validation must map to HTTP 422
    /// (family convention; spec §6/§9, entity spec T-2).
    #[test]
    fn blank_name_validation_is_422() {
        let org = Organization::new("   ");
        let err = validate(&org).expect_err("blank name must fail validation");
        match err {
            Error::CustomError(status, _) => {
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            }
            other => panic!("expected CustomError(422), got {other:?}"),
        }
    }

    /// The companion to the 422 pin: a real name passes validation.
    #[test]
    fn non_blank_name_passes_validation() {
        let org = Organization::new("Acme, Inc.");
        assert!(validate(&org).is_ok());
    }

    /// DB-free pin: the batch-dedup scan cap is the named constant the
    /// handler queries with, so a scan returning exactly this many rows
    /// is the truncation trigger. Pinning the value keeps the constant
    /// the single source of truth (request-level truncation behaviour is
    /// exercised by the Postgres-gated suite).
    #[test]
    fn deduplicate_scan_cap_is_pinned() {
        assert_eq!(CHECK_DUPLICATES_SCAN_CAP, 1000);
    }

    /// The blocked-candidate limit is a *candidate* bound, not a table
    /// scan: it must stay well under the batch cap, or blocking would be
    /// no cheaper than the scan it replaced.
    #[test]
    fn check_duplicates_candidate_limit_is_pinned() {
        assert_eq!(CHECK_DUPLICATES_CANDIDATE_LIMIT, 200);
        assert!(
            (CHECK_DUPLICATES_CANDIDATE_LIMIT as u64) < CHECK_DUPLICATES_SCAN_CAP,
            "blocking must consider fewer records than a full scan"
        );
    }

    /// The default page sizes are the pre-pagination caps, so omitting
    /// `limit` returns exactly what these endpoints always returned.
    #[test]
    fn page_defaults_match_the_old_caps() {
        assert_eq!(SEARCH_DEFAULT_LIMIT, 50);
        assert_eq!(LIST_DEFAULT_LIMIT, 100);
    }

    /// This crate's bounds: no `limit` is the default, a `limit` up to
    /// [`MAX_LIMIT`] is taken, and anything else is refused, never clamped.
    #[test]
    fn a_page_takes_its_limit_or_refuses_it() {
        let page = |query: &str| {
            let uri = format!("/api/organizations{query}").parse().unwrap();
            CursorPage::new(crate::cursor_key::key(), limits(LIST_DEFAULT_LIMIT), &uri)
        };
        assert_eq!(page("").unwrap().limit(), LIST_DEFAULT_LIMIT);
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
        let uri = "/api/organizations?cursor=AQAAAAAAAAAK".parse().unwrap();
        assert!(
            CursorPage::new(crate::cursor_key::key(), limits(LIST_DEFAULT_LIMIT), &uri).is_err()
        );
    }

    /// The next link is only sent while more rows follow.
    #[test]
    fn the_next_link_follows_more() {
        let uri = "/api/organizations/search?q=acme&limit=2".parse().unwrap();
        let page =
            CursorPage::new(crate::cursor_key::key(), limits(SEARCH_DEFAULT_LIMIT), &uri).unwrap();
        let more = with_next(&page, true, vec!["a", "b"]);
        let link = more.headers()["link"].to_str().unwrap();
        assert!(
            link.starts_with("</api/organizations/search?q=acme&limit=2&cursor="),
            "{link}"
        );
        assert!(
            with_next(&page, false, vec!["a"])
                .headers()
                .get("link")
                .is_none()
        );
    }

    /// A corrupt (non-UUID) index hit is dropped rather than failing the
    /// whole search.
    #[test]
    fn parse_pids_drops_unparseable_hits() {
        let good = uuid::Uuid::new_v4();
        let parsed = parse_pids(&[good.to_string(), "not-a-uuid".to_string()]);
        assert_eq!(parsed, vec![good]);
    }

    /// Review statuses serialize as the family's lowercase wire tokens,
    /// and the stored-token parse round-trips them.
    #[test]
    fn review_status_wire_tokens_round_trip() {
        for status in [
            ReviewStatus::Pending,
            ReviewStatus::Confirmed,
            ReviewStatus::Rejected,
            ReviewStatus::AutoMerged,
        ] {
            let token = review_status_token(status);
            assert_eq!(
                serde_json::to_value(status).unwrap(),
                serde_json::json!(token)
            );
            assert_eq!(parse_review_status(token), status);
        }
        // Unknown stored tokens read as pending, never panic.
        assert_eq!(parse_review_status("garbage"), ReviewStatus::Pending);
    }

    /// Only the two operator verdicts parse as decisions — `pending` /
    /// `automerged` are refused at the serde boundary.
    #[test]
    fn decision_wire_tokens() {
        let ok: ReviewDecisionRequest =
            serde_json::from_value(serde_json::json!({"status": "confirmed"})).unwrap();
        assert_eq!(ok.status, ReviewDecision::Confirmed);
        let ok: ReviewDecisionRequest =
            serde_json::from_value(serde_json::json!({"status": "rejected"})).unwrap();
        assert_eq!(ok.status, ReviewDecision::Rejected);
        assert!(
            serde_json::from_value::<ReviewDecisionRequest>(
                serde_json::json!({"status": "pending"})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<ReviewDecisionRequest>(
                serde_json::json!({"status": "automerged"})
            )
            .is_err()
        );
    }

    // ─── match evidence (agents/share/match-evidence.md) ────────────

    use organization_matcher::{IdentifierScheme, OrgIdentifier};

    fn with_lei(name: &str, lei: &str) -> Organization {
        let mut org = Organization::new(name);
        org.identifiers.push(OrgIdentifier {
            scheme: IdentifierScheme::Lei,
            value: lei.into(),
        });
        org
    }

    fn scored(a: &Organization, b: &Organization) -> MatchResult {
        MatchingEngine::new(MatchConfig::default()).match_organizations(a, b)
    }

    /// A name-only agreement is alike but proves little: above the
    /// auto-merge threshold it still queues `pending`.
    #[test]
    fn a_consistent_pair_is_never_automerged() {
        let a = Organization::new("Zephyrine Holdings");
        let r = scored(&a, &a.clone());
        assert!(r.score >= 0.95);
        assert_eq!(r.evidence.strength, MatchStrength::Consistent);
        assert_eq!(review_status_for(&r, Some(0.9)), ReviewStatus::Pending);
    }

    /// A shared LEI is proof: above the threshold it is `automerged`;
    /// without a threshold nothing is marked.
    #[test]
    fn a_proven_pair_is_automerged_only_with_a_threshold() {
        let lei = "5493001KJTIIGC8Y1R12";
        let r = scored(&with_lei("Acme, Inc.", lei), &with_lei("Acme Inc", lei));
        assert_eq!(r.evidence.strength, MatchStrength::Proven);
        assert_eq!(review_status_for(&r, Some(0.95)), ReviewStatus::AutoMerged);
        assert_eq!(review_status_for(&r, None), ReviewStatus::Pending);
        // Below the threshold, even proof waits for review.
        assert_eq!(review_status_for(&r, Some(1.01)), ReviewStatus::Pending);
    }

    /// Two different LEIs contradict, whatever the name says.
    #[test]
    fn a_contradicted_pair_is_never_automerged() {
        let r = scored(
            &with_lei("Zephyrine Holdings", "5493001KJTIIGC8Y1R12"),
            &with_lei("Zephyrine Holdings", "529900T8BM49AURSDO55"),
        );
        assert!(r.score >= 0.95);
        assert_eq!(r.evidence.strength, MatchStrength::Contradicted);
        assert_eq!(review_status_for(&r, Some(0.5)), ReviewStatus::Pending);
    }

    /// A row queued before the `evidence` column existed reads as
    /// `None`, and evidence JSON written before `components` existed
    /// still decodes.
    #[test]
    fn stored_evidence_tolerates_old_rows() {
        assert!(stored_evidence(None).is_none());
        assert!(stored_evidence(Some(&serde_json::Value::Null)).is_none());
        let old = serde_json::json!({
            "weight_bits": 9.9, "fields_compared": 1,
            "contradictions": [], "strength": "consistent"
        });
        let ev = stored_evidence(Some(&old)).expect("old evidence decodes");
        assert_eq!(ev.strength, MatchStrength::Consistent);
        assert!(ev.components.is_empty());
        // A whole old `MatchResult` without `evidence` still decodes too.
        let r = scored(&Organization::new("A"), &Organization::new("A"));
        let mut v = serde_json::to_value(&r).unwrap();
        v.as_object_mut().unwrap().remove("evidence");
        let back: MatchResult = serde_json::from_value(v).unwrap();
        assert_eq!(back.evidence.strength, MatchStrength::NonMatch);
    }

    /// Evidence carries component names and bits, never field values,
    /// so it is safe beside a masked view.
    #[test]
    fn evidence_carries_no_field_values() {
        let a = with_lei("Zephyrine Holdings", "5493001KJTIIGC8Y1R12");
        let b = with_lei("Zephyrine Holdings", "529900T8BM49AURSDO55");
        let json = serde_json::to_string(&scored(&a, &b).evidence).unwrap();
        for value in [
            "Zephyrine",
            "zephyrine",
            "5493001KJTIIGC8Y1R12",
            "529900T8BM49AURSDO55",
        ] {
            assert!(!json.contains(value), "{value} leaked into {json}");
        }
        assert!(json.contains("identifier:lei"));
    }
}
