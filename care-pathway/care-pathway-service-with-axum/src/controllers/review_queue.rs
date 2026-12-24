//! The stored duplicate-**review queue** (§13 T-10, the native bulk
//! import/export API; CP-T1, the batch scan): `POST
//! /api/care-pathways/deduplicate`, `GET
//! /api/care-pathways/review-queue`, `POST
//! /api/care-pathways/review-queue/{id}/decision`.
//!
//! Every sibling entity that has a review queue
//! (person / worker / place / thing / organization,
//! `agents/share/match-search-merge.md` "Review queue"; case added its
//! own during its own BLK-5) exposes these endpoints; this closes the
//! same gap for care-pathway. Two writers feed the queue: the bulk-import
//! pipeline (`crate::bulk::pipeline::create_and_queue_for_review`,
//! `provenance = "import"`) and, since CP-T1, `deduplicate`'s own
//! pairwise batch scan (`provenance = "operator"`) — the same
//! stored-pair-upsert primitive either way, so a re-scan refreshes scores
//! without disturbing a pair a human already decided.
//!
//! Every stored pair carries the matcher's match **evidence**
//! (`agents/share/match-evidence.md`), and the batch scan marks a pair
//! `automerged` only when its score clears the auto-merge threshold
//! **and** its evidence is `Proven` (`initial_status`). A `Consistent`
//! or `Contradicted` pair is queued `pending` whatever its score. Nothing
//! here performs a merge: `automerged` is a disposition, as in the
//! sibling registries, and the merge itself stays `POST /merge`.

use axa::cursor_pagination::{CursorLimits, CursorPage};
use axa::error::ErrorDetail;
use axa::extract::{Json, Path, Query};
use axa::prelude::*;
use axum::extract::{OriginalUri, State};
use axum::http::StatusCode;
use care_pathway_matcher::{Evidence, MatchConfig, MatchStrength, MatchingEngine};
use serde::{Deserialize, Serialize};

use crate::auth::MaybeAuthUser;
use crate::controllers::care_pathways::{
    CHECK_DUPLICATES_SCAN_CAP, candidate_pids, record_rejection,
};
use crate::models::audit_logs::Model as AuditModel;
use crate::models::care_pathways::Model as PathwayModel;

/// Review disposition of one queued duplicate pair, in the family's
/// lowercase wire tokens (matching person/worker/place/thing/organization
/// and case).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum ReviewStatus {
    /// Awaiting manual review.
    Pending,
    /// Confirmed as a duplicate — ready for merge.
    Confirmed,
    /// Rejected — not a duplicate.
    Rejected,
    /// Auto-merge eligible: score at or above the auto-merge threshold
    /// and evidence `Proven` (see [`initial_status`]).
    AutoMerged,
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
    /// First care pathway in the candidate pair (public id).
    pathway_id_a: String,
    /// Second care pathway in the candidate pair (public id).
    pathway_id_b: String,
    /// Overall match score for the pair, in `[0.0, 1.0]`.
    match_score: f64,
    /// Confidence band label (matcher's `Confidence`, lowercased).
    match_quality: String,
    /// How the pair was detected.
    detection_method: String,
    /// Per-component score breakdown, as stored at detection time.
    score_breakdown: Option<serde_json::Value>,
    /// Current review state.
    status: ReviewStatus,
    /// How the pair was first surfaced (`operator` / `import` /
    /// `matcher_suggested`; §13 T-10).
    provenance: String,
    /// The matcher's match evidence for the pair (component names and
    /// bits, never field values); `null` on items queued before
    /// evidence was stored.
    evidence: Option<serde_json::Value>,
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
        pathway_id_a: row.record_id_a.to_string(),
        pathway_id_b: row.record_id_b.to_string(),
        match_score: row.match_score,
        match_quality: row.match_quality.clone(),
        detection_method: row.detection_method.clone(),
        score_breakdown: row.score_breakdown.clone(),
        status: parse_review_status(&row.status),
        provenance: row.provenance.clone(),
        evidence: row.evidence.clone(),
        reviewed_by: row.reviewed_by.clone(),
        created_at: row.created_at,
        reviewed_at: row.reviewed_at,
    }
}

/// The items of `rows` `caller` may see (UPD-2): one naming a pathway it
/// may not read, or one that no longer exists, is left out. All of them
/// while enforcement is off.
///
/// # Errors
///
/// A DB error when the lookup fails.
async fn visible_items(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    rows: &[crate::models::review_queue::ReviewQueueRow],
) -> Result<Vec<ReviewQueueItem>> {
    if !crate::auth::require_auth() {
        return Ok(rows.iter().map(review_row_to_item).collect());
    }
    let pids: Vec<uuid::Uuid> = rows
        .iter()
        .flat_map(|row| [row.record_id_a, row.record_id_b])
        .collect();
    let readable: std::collections::HashSet<uuid::Uuid> = PathwayModel::find_by_pids(db, &pids)
        .await?
        .iter()
        .filter(|row| is_readable(caller, row))
        .map(|row| row.pid)
        .collect();
    Ok(rows
        .iter()
        .filter(|row| readable.contains(&row.record_id_a) && readable.contains(&row.record_id_b))
        .map(review_row_to_item)
        .collect())
}

/// Whether `caller` may read the stored `row`, masked or not. A payload
/// that does not parse is not readable, since no policy can be evaluated on
/// it.
fn is_readable(caller: &MaybeAuthUser, row: &PathwayModel) -> bool {
    row.to_pathway()
        .is_ok_and(|pathway| crate::auth::read_visibility(caller, &pathway).is_some())
}

/// Request body for the batch-scan endpoint; every field optional.
#[derive(Debug, Deserialize)]
struct BatchDeduplicationRequest {
    /// Optional score threshold overriding the matcher's own `is_match`
    /// verdict: without one, the matcher's own boundary decides; with
    /// one, `score >= threshold` does.
    #[serde(default)]
    threshold: Option<f64>,
    /// Score at or above which a **`Proven`** pair is marked
    /// `automerged`. Default [`DEFAULT_AUTO_MERGE_THRESHOLD`].
    #[serde(default = "default_auto_merge_threshold")]
    auto_merge_threshold: f64,
    /// Most records scanned as probes by this request, 1 to
    /// [`CHECK_DUPLICATES_SCAN_CAP`] (the default).
    #[serde(default)]
    limit: Option<u64>,
    /// Continue after this record: the previous response's `next_after`.
    #[serde(default)]
    after: Option<uuid::Uuid>,
}

/// Default auto-merge score threshold, the family's (person/worker).
pub const DEFAULT_AUTO_MERGE_THRESHOLD: f64 = 0.95;

/// serde default for [`BatchDeduplicationRequest::auto_merge_threshold`].
fn default_auto_merge_threshold() -> f64 {
    DEFAULT_AUTO_MERGE_THRESHOLD
}

impl Default for BatchDeduplicationRequest {
    fn default() -> Self {
        Self {
            threshold: None,
            auto_merge_threshold: DEFAULT_AUTO_MERGE_THRESHOLD,
            limit: None,
            after: None,
        }
    }
}

/// The status a newly found pair is queued with: `automerged` only when
/// `score >= auto_merge_threshold` **and** the evidence is
/// [`MatchStrength::Proven`] (`agents/share/match-evidence.md` §4).
/// `Consistent` and `Contradicted` pairs are `pending` at any score.
fn initial_status(score: f64, evidence: &Evidence, auto_merge_threshold: f64) -> ReviewStatus {
    if score >= auto_merge_threshold && evidence.strength == MatchStrength::Proven {
        ReviewStatus::AutoMerged
    } else {
        ReviewStatus::Pending
    }
}

/// Response for the batch scan, in the family's report shape.
#[derive(Debug, Serialize)]
struct BatchDeduplicationResponse {
    /// Number of care pathways scanned.
    pathways_scanned: usize,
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
    /// Stored pairs currently `automerged` (score over the auto-merge
    /// threshold and evidence `Proven`).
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

/// Batch-scan stored care pathways for likely duplicates.
///
/// `POST /api/care-pathways/deduplicate` (a destructive-classed POST
/// under ABAC, like merge and import —
/// `crate::auth::DESTRUCTIVE_POST_SUFFIXES`). Takes up to `limit` active
/// rows, newest first, from `after`. Every pair among them is scored, and
/// when the registry holds more, each is also scored against its blocked
/// candidates elsewhere (as `check-duplicates`), so every record is reached
/// over successive calls (AUD-M22). Hits are **persisted** in the stored
/// `review_queue` (normalized-pair upsert: re-scans refresh scores,
/// decided rows keep their decision, ids stay stable). The response
/// reports the STORED rows, without those the caller may not see
/// ([`visible_items`]). Does not merge anything — confirming a pair
/// is a separate, manual step (`POST .../review-queue/{id}/decision`
/// then the pathway's own `POST /merge`).
///
/// # Errors
///
/// `422` for a bad `limit` or `after`; `503` when records lie outside the
/// page and the search index is unavailable; DB, payload-parse and
/// review-queue-write errors.
#[allow(clippy::too_many_lines)] // linear scan + persist + report walk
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
            PathwayModel::id_of(&ctx.db, pid)
                .await?
                .ok_or_else(|| unprocessable("after names no care pathway"))?,
        ),
    };
    let engine = MatchingEngine::new(MatchConfig::default());
    // One more than the scan takes, to tell whether any are left.
    let mut rows = PathwayModel::list_before(&ctx.db, before, limit + 1).await?;
    let more = rows.len() as u64 > limit;
    rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    let next_after = if more {
        rows.last().map(|row| row.pid)
    } else {
        None
    };
    let all_records_scanned = before.is_none() && !more;
    let mut pathways: Vec<(uuid::Uuid, care_pathway_matcher::CarePathway)> = rows
        .iter()
        .map(|row| Ok((row.pid, row.to_pathway()?)))
        .collect::<Result<_>>()?;
    let scanned = pathways.len();
    // With records outside this page, find each probe's likely duplicates
    // among them through the search index.
    let mut outside: Vec<(usize, uuid::Uuid)> = Vec::new();
    if !all_records_scanned {
        let index = crate::search::engine().ok_or_else(search_unavailable)?;
        let page: std::collections::HashSet<uuid::Uuid> =
            pathways.iter().map(|(pid, _)| *pid).collect();
        for (i, (_, pathway)) in pathways.iter().enumerate() {
            let pids = candidate_pids(&ctx.db, index, pathway)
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
        for row in PathwayModel::find_by_pids(&ctx.db, chunk).await? {
            at.insert(row.pid, pathways.len());
            pathways.push((row.pid, row.to_pathway()?));
        }
    }
    // Value frequencies counted over the records this scan loaded
    // (match-evidence.md §7); below the population floor, none.
    let freqs = crate::frequencies::from_pathways(pathways.iter().map(|(_, p)| p));
    // Upper-triangular over the page, so each unordered pair is scored once
    // and no record is compared with itself; then the pairs reaching out.
    let within = (0..scanned).flat_map(|i| (i + 1..scanned).map(move |j| (i, j)));
    let reaching = outside
        .iter()
        .filter_map(|(i, pid)| at.get(pid).map(|j| (*i, *j)));
    let mut new_items = Vec::new();
    for (i, j) in within.chain(reaching) {
        let r = engine.match_care_pathways_with_frequencies(&pathways[i].1, &pathways[j].1, &freqs);
        let is_dup = req.threshold.map_or(r.is_match, |t| r.score >= t);
        if is_dup {
            new_items.push(crate::models::review_queue::NewReviewItem {
                record_id_a: pathways[i].0,
                record_id_b: pathways[j].0,
                match_score: r.score,
                match_quality: format!("{:?}", r.confidence).to_lowercase(),
                detection_method: "batch_deduplication".to_string(),
                score_breakdown: serde_json::to_value(&r.breakdown).ok(),
                status: review_status_token(initial_status(
                    r.score,
                    &r.evidence,
                    req.auto_merge_threshold,
                ))
                .to_string(),
                provenance: "operator".to_string(),
                evidence: serde_json::to_value(&r.evidence).ok(),
            });
        }
    }
    let stored = crate::models::review_queue::upsert(&ctx.db, &new_items).await?;
    let review_items = visible_items(&ctx.db, &caller, &stored).await?;
    let queued_for_review = review_items
        .iter()
        .filter(|i| i.status == ReviewStatus::Pending)
        .count();
    let auto_merged = review_items
        .iter()
        .filter(|i| i.status == ReviewStatus::AutoMerged)
        .count();
    format::json(BatchDeduplicationResponse {
        pathways_scanned: scanned,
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

/// Review-queue page sizes: 100 when none is asked for, and a `limit`
/// above [`MAX_LIMIT`](crate::controllers::care_pathways::MAX_LIMIT)
/// refused with a `422`, never clamped (`agents/share/restful.md`).
const REVIEW_QUEUE_LIMITS: CursorLimits = CursorLimits {
    default_limit: 100,
    max_limit: crate::controllers::care_pathways::MAX_LIMIT,
};

/// Response for the review-queue list endpoint.
#[derive(Debug, Serialize)]
struct ReviewQueueListResponse {
    /// The stored review-queue items on this page (newest first).
    items: Vec<ReviewQueueItem>,
    /// Number of items on this page, not in the queue: whether more
    /// follow is the `Link: rel="next"` header's answer.
    total: usize,
}

/// List the stored duplicate review queue (newest first).
///
/// `GET /api/care-pathways/review-queue[?status=&limit=&cursor=]`, one
/// page at a time by signed cursor like `GET /api/care-pathways`: a
/// `Link: rel="next"` header while more rows follow, and a `422` for a
/// `limit` above 500, a cursor this service did not sign, or an unknown
/// status token. An item naming a pathway the caller may not read is left
/// out ([`visible_items`]).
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
    let page = CursorPage::new(crate::cursor_key::key(), REVIEW_QUEUE_LIMITS, &uri)?;
    let rows = crate::models::review_queue::list(
        &ctx.db,
        query.status.as_deref(),
        page.offset(),
        page.limit() + 1,
    )
    .await?;
    let (rows, more_follow) = page.split(rows);
    let items = visible_items(&ctx.db, &caller, &rows).await?;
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
/// `404` where the review queue would not list the item to this caller (a
/// pathway it may not read, or one that no longer exists), so a refusal
/// tells it nothing the list hides; `403` where it may not write one of the
/// two.
async fn authorize_review(
    db: &sqlx::PgPool,
    caller: &MaybeAuthUser,
    row: &crate::models::review_queue::ReviewQueueRow,
) -> Result<()> {
    if !crate::auth::require_auth() {
        return Ok(());
    }
    let pair = PathwayModel::find_by_pids(db, &[row.record_id_a, row.record_id_b]).await?;
    if pair.len() < 2 || !pair.iter().all(|side| is_readable(caller, side)) {
        return Err(Error::NotFound);
    }
    for side in &pair {
        crate::auth::authorize_record_write(
            caller,
            authentication_verifier::Action::Write,
            &side.to_pathway()?,
        )
        .map_err(record_rejection)?;
    }
    Ok(())
}

/// Decide one `pending` review item (`confirmed` or `rejected`).
///
/// `POST /api/care-pathways/review-queue/{id}/decision`. The transition
/// guard is first-writer-wins in SQL: only a `pending` item can be
/// decided; an already-decided item is `422`, an unknown id `404`. The
/// reviewer identity is the verified bearer `sub` when present, and each
/// decision writes a `review_decision` audit row. The caller must be allowed
/// to read and write both pathways ([`authorize_review`]).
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
    let reviewed_by = caller.actor().map(str::to_string);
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

/// The review-queue routes, mounted under `/api/care-pathways`. Kept
/// separate from `controllers::care_pathways::routes()` so this
/// controller's module boundary matches its own file; `app.rs` mounts
/// this before `care_pathways::routes()` so `/review-queue` is not
/// shadowed by the `/{pid}` capture.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/care-pathways")
        .add("/deduplicate", post(deduplicate))
        .add("/review-queue", get(get_review_queue))
        .add("/review-queue/{id}/decision", post(review_decision))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(strength: MatchStrength) -> Evidence {
        Evidence {
            strength,
            ..Evidence::default()
        }
    }

    #[test]
    fn only_a_proven_pair_over_the_threshold_is_automerged() {
        let t = DEFAULT_AUTO_MERGE_THRESHOLD;
        assert_eq!(
            initial_status(1.0, &evidence(MatchStrength::Proven), t),
            ReviewStatus::AutoMerged
        );
        assert_eq!(
            initial_status(0.9, &evidence(MatchStrength::Proven), t),
            ReviewStatus::Pending
        );
        for s in [
            MatchStrength::Consistent,
            MatchStrength::Contradicted,
            MatchStrength::NonMatch,
        ] {
            assert_eq!(initial_status(1.0, &evidence(s), t), ReviewStatus::Pending);
        }
    }

    #[test]
    fn an_empty_request_defaults_the_auto_merge_threshold() {
        let req: BatchDeduplicationRequest = serde_json::from_str("{}").expect("parse");
        assert!((req.auto_merge_threshold - DEFAULT_AUTO_MERGE_THRESHOLD).abs() < f64::EPSILON);
        assert!(req.threshold.is_none());
    }
}
