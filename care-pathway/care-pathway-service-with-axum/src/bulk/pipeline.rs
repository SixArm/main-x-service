//! The import/export pipeline — the testable core of the native bulk
//! worker (`agents/share/bulk-import-export.md` §6, §7; crate spec §9.4,
//! §13 T-10).
//!
//! [`process_import_job`](crate::bulk::pipeline::process_import_job) and [`process_export_job`](crate::bulk::pipeline::process_export_job) carry the whole
//! per-row / per-job logic and take a plain `&PgPool`, so the
//! axa background worker ([`crate::bulk::worker`]) is a thin adapter
//! and the logic is exercised directly by request-level tests without
//! going through the multipart/JSON handler layer.
//!
//! **Import** (per row): parse → validate (the same
//! [`crate::validation::problems`] single-create uses, so the same
//! `422`-shaped reasons) → resolve the stable key (§9.4: deterministic
//! identifier → provider-scoped pathway code → explicit `pid`). A row
//! carrying a real key **upserts in place** when it matches an existing
//! record (idempotent re-import), else **creates**. A **keyless** row
//! ([`stable_key::is_keyless`]) instead runs the same search-blocking +
//! matcher duplicate detection `POST /check-duplicates` uses: a likely
//! duplicate (score ≥ [`crate::bulk::IMPORT_REVIEW_THRESHOLD`]) still
//! **creates** the row (a bulk load must never silently drop legitimate
//! data) but also queues a `provenance = "import"` pair in the stored
//! [`crate::models::review_queue`], so an operator sees it flagged rather
//! than discovering it only on a later batch scan; no candidate above
//! threshold ⇒ a plain create, same as a keyed row with no match. Invalid
//! rows are skipped and recorded in the error report; they never abort
//! the load. Every written row goes through
//! [`crate::streaming::create_and_emit`] /
//! [`crate::streaming::update_and_emit`], which emit the normal
//! `created`/`updated` event, write the normal audit row, and update the
//! search index — a bulk-imported pathway is indistinguishable, after
//! the fact, from one created interactively. The row's `active` column
//! (export-only, `crate::bulk::columns`'s "known limitation") is parsed
//! but never applied.
//!
//! Both **JSONL** ([`jsonl`], the lossless reference) and **CSV/TSV**
//! ([`csv`], the operator/spreadsheet format) are accepted on import,
//! selected by the job's declared [`BulkFormat`].
//!
//! **Export**: honour the care-pathway list/search filter, streaming
//! matching records to a JSONL or CSV/TSV buffer per the job's
//! [`BulkFormat`]. By default (the [`MaskingProfile::Masked`] profile)
//! every record is run through [`crate::privacy::mask_pathway`] before
//! encoding, so a bulk export never reveals more than the masked read
//! view (§8); the privileged [`MaskingProfile::Full`] profile leaves
//! records unmasked and is gated at the handler.
//!
//! Deferred (noted, not built): a real soft-deleted-record export query
//! (`include_soft_deleted = true` is rejected — at the handler, before a
//! job is even created — as not-yet-supported rather than leaking or
//! ignoring it).

use axa::postgres_sqlx::Db;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use axa::Error;
use care_pathway_matcher::{CarePathway, Confidence, MatchConfig, MatchResult, MatchingEngine};

use crate::auth::MaybeAuthUser;
use crate::controllers::care_pathways::candidate_pids;
use crate::models::care_pathways::Model as PathwayModel;
use crate::models::review_queue::{self, NewReviewItem};
use crate::privacy::mask_pathway;
use crate::streaming;

use super::error_report::ErrorRow;
use super::stable_key::{StableKey, resolve_stable_key};
use super::{BulkFormat, MaskingProfile, csv, jsonl, stable_key};

/// Parameters for an import run.
#[derive(Debug, Clone, Default)]
pub struct ImportParams {
    /// Validate + classify but commit nothing (§4). Counts reflect the
    /// would-be result; no records are written.
    pub dry_run: bool,
    /// The acting user pid (bearer `sub`), threaded into every emitted
    /// event/audit row, when known.
    pub actor: Option<String>,
    /// Who submitted the job, for the record-level decision on each
    /// care pathway a row would replace. With `CARE_PATHWAY_REQUIRE_AUTH` on,
    /// no caller means every such row is refused.
    pub caller: MaybeAuthUser,
}

/// The reconciled outcome of an import run. Invariant:
/// `rows_total == rows_created + rows_upserted + rows_errored`.
///
/// `rows_to_review` is **not** a fourth exclusive bucket — a keyless row
/// with a likely duplicate is still created (never silently dropped) and
/// *also* counted here, so `rows_to_review <= rows_created`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportOutcome {
    /// Total non-blank record rows seen.
    pub rows_total: u64,
    /// Rows inserted as new records (includes any queued for review).
    pub rows_created: u64,
    /// Rows upserted onto an existing record.
    pub rows_upserted: u64,
    /// Of `rows_created`, how many were also queued in the review queue
    /// (`provenance = "import"`) because a keyless row matched a likely
    /// duplicate above [`crate::bulk::IMPORT_REVIEW_THRESHOLD`].
    pub rows_to_review: u64,
    /// Rows that failed parse/validation/persistence.
    pub rows_errored: u64,
    /// The per-row error report (§7).
    pub errors: Vec<ErrorRow>,
}

/// Parameters for an export run — the care-pathway search filter (§4)
/// plus the §8 privacy controls.
#[derive(Debug, Clone)]
pub struct ExportParams {
    /// Optional full-text search query; when set, uses the Tantivy index
    /// (exact mode), else pages active records via `list_paged`.
    pub query: Option<String>,
    /// Max records for the unfiltered listing path.
    pub limit: u64,
    /// Offset for the unfiltered listing path.
    pub offset: u64,
    /// Masking profile applied to every exported record (§8). Defaults
    /// to [`MaskingProfile::Masked`]; [`MaskingProfile::Full`] is
    /// privileged.
    pub masking_profile: MaskingProfile,
    /// Whether to include soft-deleted records (§8). Defaults to
    /// `false` (active-only). `true` is privileged **and** not yet
    /// supported, so [`process_export_job`] rejects it rather than
    /// silently leaking or ignoring it.
    pub include_soft_deleted: bool,
    /// Output format — [`jsonl`] (the lossless reference) or [`csv`]
    /// (the operator/spreadsheet format, shared with `tsv`). Defaults to
    /// [`BulkFormat::Jsonl`].
    pub format: BulkFormat,
    /// Who submitted the job, for the record-level read decision on each
    /// care pathway. With `CARE_PATHWAY_REQUIRE_AUTH` on, no caller means
    /// nothing is exported.
    pub caller: MaybeAuthUser,
}

impl Default for ExportParams {
    fn default() -> Self {
        Self {
            query: None,
            limit: 10_000,
            offset: 0,
            masking_profile: MaskingProfile::Masked,
            include_soft_deleted: false,
            format: BulkFormat::Jsonl,
            caller: MaybeAuthUser::default(),
        }
    }
}

/// Whether an export request needs **elevated authorisation** (§8): the
/// unmasked [`MaskingProfile::Full`] profile or soft-deleted inclusion.
/// The default (masked, active-only) export is not privileged. Pure, so
/// the handler and its tests share one definition of "privileged".
#[must_use]
pub fn export_requires_elevation(
    masking_profile: MaskingProfile,
    include_soft_deleted: bool,
) -> bool {
    masking_profile.is_full() || include_soft_deleted
}

/// Clamp a caller-supplied export `limit` to [`crate::bulk::MAX_EXPORT_ROWS`]
/// (SEC-B2), so an export can never be asked to buffer an unbounded result
/// set. Pure, so the worker's param mapping and its tests share one
/// definition of the ceiling.
#[must_use]
pub fn clamp_export_limit(requested: u64) -> u64 {
    requested.min(crate::bulk::MAX_EXPORT_ROWS)
}

/// Apply the export masking profile to a batch of `(pid, active,
/// pathway)` rows (§8): the default [`MaskingProfile::Masked`] runs each
/// record through [`mask_pathway`]; [`MaskingProfile::Full`] returns them
/// unchanged. Pure and DB-free so it is unit-testable without a database.
#[must_use]
pub fn apply_masking(
    rows: Vec<(Uuid, bool, CarePathway)>,
    masking_profile: MaskingProfile,
) -> Vec<(Uuid, bool, CarePathway)> {
    match masking_profile {
        MaskingProfile::Full => rows,
        MaskingProfile::Masked => rows
            .into_iter()
            .map(|(pid, active, pathway)| (pid, active, mask_pathway(&pathway)))
            .collect(),
    }
}

/// Resolve the existing record (if any) that `key` points at, so the
/// caller can decide create-vs-upsert. Takes a [`Db`], so the locked
/// upsert ([`import_upsert_on`]) can look up on its own transaction.
async fn find_existing(
    db: impl Into<Db<'_>>,
    key: &StableKey,
) -> axa::Result<Option<PathwayModel>> {
    match key {
        StableKey::Pid(pid) => match PathwayModel::find_by_pid(db, &pid.to_string()).await {
            Ok(model) => Ok(Some(model)),
            Err(crate::models::ModelError::EntityNotFound) => Ok(None),
            Err(e) => Err(e.into()),
        },
        StableKey::Identifier { scheme, value } => find_by_identifier(db, scheme, value)
            .await
            .map_err(Into::into),
        StableKey::ProviderPathwayCode {
            provider_id,
            pathway_code,
        } => PathwayModel::find_by_provider_and_code(db, provider_id, pathway_code)
            .await
            .map_err(Into::into),
    }
}

/// Look up the non-deleted care pathway owning a `(scheme, value)`
/// identifier, if any, via a Postgres JSONB containment query over
/// `data->'identifiers'`. Returns the first match.
///
/// `care_pathway_matcher::PathwayIdentifier` serializes to exactly
/// `{"scheme": …, "value": …}`, so the array-containment operator (`@>`)
/// matching one such object against the stored `identifiers` array is an
/// exact element match, not a partial/subset one — there is no scheme
/// this crate stores that the needle object could accidentally
/// under-match.
async fn find_by_identifier(
    db: impl Into<Db<'_>>,
    scheme: &care_pathway_matcher::IdentifierScheme,
    value: &str,
) -> crate::models::ModelResult<Option<PathwayModel>> {
    let scheme_json =
        serde_json::to_value(scheme).map_err(|e| crate::models::ModelError::Any(e.into()))?;
    let needle = serde_json::json!([{ "scheme": scheme_json, "value": value }]);
    PathwayModel::find_by_identifier_needle(db, &needle).await
}

/// The entity half of the SEC-B3 advisory-lock key.
const LOCK_ENTITY: &str = "care_pathway";

/// The stable-key half of the SEC-B3 advisory-lock key: a rendering of
/// `key` that is distinct for distinct keys.
///
/// A JSON array, tagged by the key's kind: JSON quoting makes the
/// boundaries between the parts unambiguous whatever characters a scheme,
/// value, provider or code contains, and escapes a NUL, which Postgres
/// `text` cannot hold (the defect person's first rendering had).
fn stable_key_lock_string(key: &StableKey) -> String {
    let parts = match key {
        StableKey::Identifier { scheme, value } => {
            serde_json::json!(["identifier", scheme, value])
        }
        StableKey::ProviderPathwayCode {
            provider_id,
            pathway_code,
        } => serde_json::json!(["provider_pathway_code", provider_id, pathway_code]),
        StableKey::Pid(pid) => serde_json::json!(["pid", pid]),
    };
    parts.to_string()
}

/// Take the SEC-B3 stable-key lock on `conn`, an open transaction:
/// `pg_advisory_xact_lock(hashtext('care_pathway' || ':' || key))`, held
/// until that transaction ends. A second importer of the same key blocks
/// here until the first commits, then sees its row.
///
/// Distinct keys can share a 32-bit hash, which costs only a needless
/// wait; it cannot let two importers of one key through together.
async fn lock_stable_key(conn: &mut PgConnection, key: &StableKey) -> axa::Result<()> {
    let key = stable_key_lock_string(key);
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtext($1::text || ':' || $2::text))",
        LOCK_ENTITY,
        key,
    )
    .execute(conn)
    .await
    .map_err(crate::models::ModelError::from)?;
    Ok(())
}

/// Refuse a row that would replace a care pathway `caller` may not write
/// (UPD-2). A no-op while `CARE_PATHWAY_REQUIRE_AUTH` is off.
///
/// # Errors
///
/// The refusal, as the `401` or `403` the interactive write gives; or a
/// stored payload that does not parse.
fn write_refusal(caller: &MaybeAuthUser, stored: &PathwayModel) -> axa::Result<()> {
    crate::auth::authorize_record_write(
        caller,
        authentication_verifier::Action::Write,
        &stored.to_pathway()?,
    )
    .map_err(|(status, message)| {
        Error::CustomError(status, axa::error::ErrorDetail::new("forbidden", &message))
    })
}

/// The error-report row for a write that failed: `forbidden` where the
/// caller may not write the stored record, `database` for anything else.
fn write_error(row_number: usize, error: &Error) -> ErrorRow {
    match error {
        Error::CustomError(
            axum::http::StatusCode::UNAUTHORIZED | axum::http::StatusCode::FORBIDDEN,
            _,
        ) => ErrorRow::forbidden(row_number),
        other => ErrorRow::database(row_number, other.to_string()),
    }
}

/// The idempotent per-row upsert for a **keyed** row, serialized per
/// stable key (SEC-B3): on its own transaction, take the stable-key
/// advisory lock, find the existing record by stable key, then update or
/// create it through [`streaming::update_on`] / [`streaming::create_on`]
/// — exactly the interactive handlers' write path, so a bulk-imported row
/// gets the same event, audit and index side effects as one written
/// interactively. Returns `(saved, was_upsert)`.
///
/// A row that would replace a stored care pathway first takes the
/// record-level `write` decision for `caller` on what is stored (UPD-2),
/// as `PUT` does.
///
/// Without the lock, two importers of one stable key could both miss in
/// [`find_existing`] and both create a row.
///
/// # Errors
///
/// When the lock, the lookup, the write or the commit fails, or the
/// decision is a refusal ([`write_refusal`]); the transaction rolls back
/// and the lock is released.
async fn import_upsert(
    db: &PgPool,
    key: &StableKey,
    pathway: &CarePathway,
    caller: &MaybeAuthUser,
    actor: Option<&str>,
) -> axa::Result<(PathwayModel, bool)> {
    let mut txn = db.begin().await.map_err(crate::models::ModelError::from)?;
    let (saved, was_upsert, after) =
        import_upsert_on(&mut txn, key, pathway, caller, actor).await?;
    txn.commit()
        .await
        .map_err(crate::models::ModelError::from)?;
    after.run(db).await;
    Ok((saved, was_upsert))
}

/// [`import_upsert`]'s body, on the caller's open transaction `conn`: the
/// stable-key lock, the lookup and the write all run on it, and under the
/// `outbox` transport so do the event and audit rows, so they commit
/// together with the lock still held. The caller commits, then runs the
/// returned [`streaming::AfterCommit`]. Returns `(saved, was_upsert,
/// after_commit)`.
///
/// # Errors
///
/// When the lock, the lookup or the write fails, or the decision is a
/// refusal ([`write_refusal`]).
async fn import_upsert_on(
    conn: &mut PgConnection,
    key: &StableKey,
    pathway: &CarePathway,
    caller: &MaybeAuthUser,
    actor: Option<&str>,
) -> axa::Result<(PathwayModel, bool, streaming::AfterCommit)> {
    lock_stable_key(&mut *conn, key).await?;
    if let Some(found) = find_existing(&mut *conn, key).await? {
        // Decided on the locked row, so an edit committing in between
        // cannot change what the decision was about.
        let existing = PathwayModel::find_for_update(&mut *conn, found.pid).await?;
        write_refusal(caller, &existing)?;
        let (saved, after) = streaming::update_on(&mut *conn, existing, pathway, actor).await?;
        Ok((saved, true, after))
    } else {
        let (saved, after) = streaming::create_on(&mut *conn, pathway, actor).await?;
        Ok((saved, false, after))
    }
}

/// One decoded import row, format-agnostic — the shape
/// [`decode_import_rows`] normalises both [`jsonl`] and [`csv`] down to.
///
/// The row's `active` cell is parsed by the codec but deliberately
/// dropped here (never applied on import — see `crate::bulk::columns`'s
/// module docs).
struct ImportRow {
    /// The row's own pid, when given.
    pid: Option<Uuid>,
    /// The parsed pathway, or the per-row parse error message (§7).
    parsed: std::result::Result<CarePathway, String>,
}

/// Decode `input` per `format` into per-row [`ImportRow`]s, enforcing the
/// SEC-B2 row cap uniformly regardless of format
/// (`jsonl::split_lines_capped` does this inline for JSONL; CSV/TSV is
/// checked here since `csv::decode` has no cap of its own).
fn decode_import_rows(input: &[u8], format: BulkFormat) -> axa::Result<Vec<ImportRow>> {
    match format {
        BulkFormat::Jsonl => Ok(
            jsonl::split_lines_capped(input, crate::bulk::MAX_IMPORT_ROWS)?
                .into_iter()
                .map(|line| match jsonl::parse_line(&line) {
                    Ok((_had_explicit_pid, pid, _active, pathway)) => ImportRow {
                        pid,
                        parsed: Ok(pathway),
                    },
                    Err(e) => ImportRow {
                        pid: None,
                        parsed: Err(e),
                    },
                })
                .collect(),
        ),
        // CSV and TSV share the codec; the format supplies the byte.
        BulkFormat::Csv | BulkFormat::Tsv => {
            let decoded = csv::decode(input, format.delimiter().unwrap_or(b','))?;
            if decoded.len() > crate::bulk::MAX_IMPORT_ROWS {
                return Err(Error::Message(format!(
                    "bulk import exceeds the row cap: {} rows > {}",
                    decoded.len(),
                    crate::bulk::MAX_IMPORT_ROWS
                )));
            }
            Ok(decoded
                .into_iter()
                .map(|row| match row {
                    Ok((_had_explicit_pid, pid, _active, pathway)) => ImportRow {
                        pid,
                        parsed: Ok(pathway),
                    },
                    Err(e) => ImportRow {
                        pid: None,
                        parsed: Err(e),
                    },
                })
                .collect())
        }
    }
}

/// The confidence-band label for a match result, matching the
/// classification `POST /check-duplicates` already uses
/// (`care_pathway_matcher::Confidence`, `Debug`-lowercased).
fn match_quality_label(confidence: Confidence) -> String {
    format!("{confidence:?}").to_lowercase()
}

/// Find the best duplicate candidate for a **keyless** row, above
/// [`crate::bulk::IMPORT_REVIEW_THRESHOLD`], via the same
/// search-blocking-and-matcher path `POST /check-duplicates` uses.
/// `None` when the search index is unavailable (logged, not fatal — a
/// bulk load must never silently drop legitimate data just because the
/// index is degraded), the blocking search finds nothing, or nothing
/// clears the threshold.
async fn find_keyless_duplicate(
    db: &PgPool,
    pathway: &CarePathway,
) -> Option<(PathwayModel, MatchResult)> {
    let Some(engine) = crate::search::engine() else {
        tracing::warn!(
            "bulk import: search index unavailable; keyless-row duplicate detection skipped"
        );
        return None;
    };
    let pids = match candidate_pids(db, engine, pathway).await {
        Ok(pids) => pids,
        Err(e) => {
            tracing::warn!("bulk import: candidate search failed: {e}");
            return None;
        }
    };
    if pids.is_empty() {
        return None;
    }
    let rows = match PathwayModel::find_by_pids(db, &pids).await {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!("bulk import: candidate lookup failed: {e}");
            return None;
        }
    };

    let matcher = MatchingEngine::new(MatchConfig::default());
    // The cached registry-wide value frequencies (match-evidence.md §7).
    let frequencies = crate::frequencies::current(db).await;
    let mut best: Option<(PathwayModel, MatchResult)> = None;
    for row in rows {
        let Ok(candidate) = row.to_pathway() else {
            continue;
        };
        let result =
            matcher.match_care_pathways_with_frequencies(pathway, &candidate, &*frequencies);
        if result.score < crate::bulk::IMPORT_REVIEW_THRESHOLD {
            continue;
        }
        if best.as_ref().is_none_or(|(_, b)| result.score > b.score) {
            best = Some((row, result));
        }
    }
    best
}

/// Create a keyless row that matched a likely duplicate, and queue the
/// pair in the stored review queue (`provenance = "import"`). Split out
/// of [`process_import_job`] to keep its per-row dispatch readable; only
/// called on the non-dry-run path (dry-run classifies without this).
async fn create_and_queue_for_review(
    db: &PgPool,
    pathway: &CarePathway,
    duplicate: &PathwayModel,
    result: &MatchResult,
    actor: Option<&str>,
) -> axa::Result<PathwayModel> {
    let saved = streaming::create_and_emit(db, pathway, actor).await?;
    let item = NewReviewItem {
        record_id_a: saved.pid,
        record_id_b: duplicate.pid,
        match_score: result.score,
        match_quality: match_quality_label(result.confidence),
        detection_method: "import_duplicate_detection".to_string(),
        score_breakdown: serde_json::to_value(&result.breakdown).ok(),
        // Always `pending`: an import never auto-merges, whatever the
        // evidence (match-evidence.md §4).
        status: "pending".to_string(),
        provenance: "import".to_string(),
        evidence: serde_json::to_value(&result.evidence).ok(),
    };
    if let Err(e) = review_queue::upsert(db, &[item]).await {
        tracing::warn!(
            "bulk import: failed to queue review pair for {}: {}",
            saved.pid,
            e
        );
    }
    Ok(saved)
}

/// Run a full import over an `input` byte buffer in the given `format`,
/// returning the reconciled [`ImportOutcome`] (including the per-row
/// error report).
///
/// Each successfully written row is persisted through
/// [`streaming::create_and_emit`] / [`streaming::update_and_emit`],
/// which emit the normal event + audit row and update the search index;
/// on `params.dry_run`, rows are parsed, validated, and classified but
/// nothing is written (including no review-queue row for a keyless
/// duplicate).
///
/// # Errors
///
/// Returns an error only for a whole-job failure (e.g. non-UTF-8 input,
/// an unreadable CSV header, or the SEC-B2 row cap); per-row failures
/// are captured in [`ImportOutcome::errors`], not returned.
pub async fn process_import_job(
    db: &PgPool,
    input: &[u8],
    format: BulkFormat,
    params: &ImportParams,
) -> axa::Result<ImportOutcome> {
    let rows = decode_import_rows(input, format)?;
    let mut outcome = ImportOutcome::default();
    let actor = params.actor.as_deref();

    for (idx, row) in rows.into_iter().enumerate() {
        let row_number = idx + 1;
        outcome.rows_total += 1;

        let pathway = match row.parsed {
            Ok(p) => p,
            Err(e) => {
                outcome.errors.push(ErrorRow::parse(row_number, e));
                outcome.rows_errored += 1;
                continue;
            }
        };

        let problems = crate::validation::problems(&pathway);
        if !problems.is_empty() {
            for p in problems {
                outcome.errors.push(ErrorRow::validation(row_number, "", p));
            }
            outcome.rows_errored += 1;
            continue;
        }

        let Some(key) = resolve_stable_key(row.pid, &pathway) else {
            // §6: a keyless row cannot idempotently upsert, so it runs
            // through duplicate detection instead of a blind create.
            debug_assert!(stable_key::is_keyless(row.pid, &pathway));
            let duplicate = find_keyless_duplicate(db, &pathway).await;
            if let Some((dup_row, result)) = duplicate {
                if params.dry_run {
                    outcome.rows_created += 1;
                    outcome.rows_to_review += 1;
                    continue;
                }
                match create_and_queue_for_review(db, &pathway, &dup_row, &result, actor).await {
                    Ok(_saved) => {
                        outcome.rows_created += 1;
                        outcome.rows_to_review += 1;
                    }
                    Err(e) => {
                        outcome
                            .errors
                            .push(ErrorRow::database(row_number, e.to_string()));
                        outcome.rows_errored += 1;
                    }
                }
                continue;
            }

            if params.dry_run {
                outcome.rows_created += 1;
                continue;
            }
            match streaming::create_and_emit(db, &pathway, actor).await {
                Ok(_saved) => outcome.rows_created += 1,
                Err(e) => {
                    outcome
                        .errors
                        .push(ErrorRow::database(row_number, e.to_string()));
                    outcome.rows_errored += 1;
                }
            }
            continue;
        };

        if params.dry_run {
            let would_upsert = match find_existing(db, &key).await {
                Ok(Some(existing)) => write_refusal(&params.caller, &existing).map(|()| true),
                Ok(None) => Ok(false),
                Err(e) => Err(e),
            };
            match would_upsert {
                Ok(true) => outcome.rows_upserted += 1,
                Ok(false) => outcome.rows_created += 1,
                Err(e) => {
                    outcome.errors.push(write_error(row_number, &e));
                    outcome.rows_errored += 1;
                }
            }
            continue;
        }

        // Find + create/update by stable key, serialized per key by the
        // SEC-B3 advisory lock (see `import_upsert`).
        match import_upsert(db, &key, &pathway, &params.caller, actor).await {
            Ok((_saved, was_upsert)) => {
                if was_upsert {
                    outcome.rows_upserted += 1;
                } else {
                    outcome.rows_created += 1;
                }
            }
            Err(e) => {
                outcome.errors.push(write_error(row_number, &e));
                outcome.rows_errored += 1;
            }
        }
    }

    Ok(outcome)
}

/// Run an export, returning the encoded byte buffer of matching records
/// **and** the number of records exported (for the audit row, §8). The
/// encoding is [`jsonl`] or [`csv`]/[`csv`] (TSV) per `params.format`.
///
/// Uses the Tantivy index (exact mode) when `params.query` is set, else
/// pages active records via `PathwayModel::list_paged`. Every record is
/// then run through [`apply_masking`] per `params.masking_profile`, so
/// the default (`Masked`) export never reveals more than the masked read
/// view; `Full` leaves records unmasked (gated at the handler).
///
/// # Errors
///
/// Returns an error when `params.include_soft_deleted` is `true` — the
/// model layer cannot express a soft-deleted listing without a larger
/// change, so rather than silently leaking or ignoring the flag the
/// export is rejected as not-yet-supported (the handler additionally
/// rejects this before a job is ever created; this is the defence-in-depth
/// check for a direct pipeline caller or a hand-edited job row). Also
/// returns an error if the underlying query, search, or format encode
/// fails.
pub async fn process_export_job(db: &PgPool, params: &ExportParams) -> axa::Result<(Vec<u8>, u64)> {
    if params.include_soft_deleted {
        return Err(Error::Message(
            "include_soft_deleted=true is not yet supported for export".to_string(),
        ));
    }

    let models: Vec<PathwayModel> =
        if let Some(q) = params.query.as_ref().filter(|q| !q.trim().is_empty()) {
            let Some(engine) = crate::search::engine() else {
                return Err(Error::Message(
                    "the search index is unavailable, so a query export cannot run".to_string(),
                ));
            };
            let limit = usize::try_from(clamp_export_limit(params.limit)).unwrap_or(usize::MAX);
            let offset = usize::try_from(params.offset).unwrap_or(usize::MAX);
            let (pids, _total) =
                engine.search_page(q, crate::search::SearchMode::Exact, limit, offset)?;
            let pids: Vec<Uuid> = pids
                .iter()
                .filter_map(|s| Uuid::parse_str(s).ok())
                .collect();
            PathwayModel::find_by_pids(db, &pids).await?
        } else {
            // Defence-in-depth: clamp again here so the listing path is
            // bounded even if a caller reaches it via an unclamped param
            // (SEC-B2).
            PathwayModel::list_paged(db, clamp_export_limit(params.limit), params.offset).await?
        };

    let mut rows = Vec::with_capacity(models.len());
    for model in models {
        let pathway = model.to_pathway()?;
        // UPD-2: the read `GET /{pid}` would give this caller. One it may
        // not read is left out, and one masked for it is masked whatever
        // the profile asked for.
        match crate::auth::read_visibility(&params.caller, &pathway) {
            None => {}
            Some(obligations) if crate::auth::is_masked(&obligations) => {
                rows.push((model.pid, model.active, mask_pathway(&pathway)));
            }
            Some(_) => rows.push((model.pid, model.active, pathway)),
        }
    }
    let rows = apply_masking(rows, params.masking_profile);
    let count = u64::try_from(rows.len()).unwrap_or(u64::MAX);

    let export_rows: Vec<(Option<Uuid>, Option<bool>, CarePathway)> = rows
        .into_iter()
        .map(|(pid, active, pathway)| (Some(pid), Some(active), pathway))
        .collect();
    let bytes = match params.format {
        BulkFormat::Jsonl => jsonl::encode(&export_rows)?,
        BulkFormat::Csv | BulkFormat::Tsv => {
            csv::encode(&export_rows, params.format.delimiter().unwrap_or(b','))?
        }
    };
    Ok((bytes, count))
}

/// DB-free unit tests for the pure helpers.
#[cfg(test)]
mod tests {
    use super::{ExportParams, MaskingProfile, apply_masking, export_requires_elevation};
    use care_pathway_matcher::CarePathway;
    use uuid::Uuid;

    fn pathway_with_provider(provider_name: &str) -> CarePathway {
        CarePathway {
            provider_name: Some(provider_name.to_string()),
            provider_id: Some("nhs-trust-1".to_string()),
            ..CarePathway::new("Acute Stroke Pathway")
        }
    }

    /// `Masked` (the default) redacts the provider name/id; `Full` leaves
    /// them intact.
    #[test]
    fn masking_applies_for_masked_and_skips_for_full() {
        let pid = Uuid::new_v4();
        let rows = vec![(pid, true, pathway_with_provider("Example NHS Trust"))];

        let masked = apply_masking(rows.clone(), MaskingProfile::Masked);
        assert_ne!(
            masked[0].2.provider_name.as_deref(),
            Some("Example NHS Trust"),
            "Masked profile redacts the provider name"
        );

        let full = apply_masking(rows, MaskingProfile::Full);
        assert_eq!(
            full[0].2.provider_name.as_deref(),
            Some("Example NHS Trust"),
            "Full profile leaves the provider name intact"
        );

        assert_eq!(
            ExportParams::default().masking_profile,
            MaskingProfile::Masked
        );
        assert!(!ExportParams::default().include_soft_deleted);
    }

    /// Only the unmasked `Full` profile or soft-deleted inclusion needs
    /// elevation; the default (masked, active-only) does not.
    #[test]
    fn elevation_required_only_for_full_or_soft_deleted() {
        assert!(!export_requires_elevation(MaskingProfile::Masked, false));
        assert!(export_requires_elevation(MaskingProfile::Full, false));
        assert!(export_requires_elevation(MaskingProfile::Masked, true));
        assert!(export_requires_elevation(MaskingProfile::Full, true));
    }

    /// SEC-B2: a caller-supplied export `limit` is clamped to the
    /// ceiling, so an export can never be asked to buffer an unbounded
    /// result set.
    #[test]
    fn export_limit_is_clamped_to_the_ceiling() {
        use super::clamp_export_limit;
        use crate::bulk::MAX_EXPORT_ROWS;
        assert_eq!(clamp_export_limit(10), 10, "under the cap is unchanged");
        assert_eq!(clamp_export_limit(MAX_EXPORT_ROWS), MAX_EXPORT_ROWS);
        assert_eq!(
            clamp_export_limit(u64::MAX),
            MAX_EXPORT_ROWS,
            "an absurd limit is clamped to the ceiling"
        );
    }
}

/// SEC-B3: the stable-key advisory lock, against a real Postgres.
#[cfg(test)]
mod stable_key_lock_tests {
    use super::{import_upsert, import_upsert_on, stable_key_lock_string};
    use crate::auth::MaybeAuthUser;
    use crate::bulk::stable_key::{StableKey, resolve_stable_key};
    use care_pathway_matcher::CarePathway;
    use sqlx::{Connection as _, PgConnection, PgPool};
    use std::time::{Duration, Instant};
    use uuid::Uuid;

    /// A pool on `DB_URL`, migrated.
    async fn connect() -> PgPool {
        let url = std::env::var("DB_URL").expect("DB_URL must be set for DB tests");
        let db = PgPool::connect(&url).await.expect("connect to DB_URL");
        crate::models::MIGRATOR
            .run(&db)
            .await
            .expect("run migrations");
        db
    }

    /// Distinct keys render distinctly, including ones a naive separator
    /// would alias.
    #[test]
    fn lock_strings_are_distinct_per_key() {
        let a = stable_key_lock_string(&StableKey::ProviderPathwayCode {
            provider_id: "a:b".into(),
            pathway_code: "c".into(),
        });
        let b = stable_key_lock_string(&StableKey::ProviderPathwayCode {
            provider_id: "a".into(),
            pathway_code: "b:c".into(),
        });
        assert_ne!(a, b);
        let pid = stable_key_lock_string(&StableKey::Pid(Uuid::nil()));
        assert_ne!(pid, a);
        assert!(!stable_key_lock_string(&StableKey::Pid(Uuid::nil())).contains('\0'));
    }

    /// Two upserts of one stable key give one row. The first runs in an
    /// open transaction that has written its row and holds the lock; the
    /// second starts while it is open. The test waits until Postgres
    /// reports the second blocked on the advisory lock before letting the
    /// first commit, so the outcome does not depend on timing: without
    /// the lock the second finishes at once, misses the uncommitted row,
    /// and creates a second one.
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn two_upserts_of_one_stable_key_give_one_row() {
        let db = connect().await;
        let provider = format!("sec-b3-{}", Uuid::new_v4());
        let pathway = CarePathway {
            provider_id: Some(provider.clone()),
            pathway_code: Some("STROKE-01".to_string()),
            ..CarePathway::new("Concurrent Import Pathway")
        };
        let key = resolve_stable_key(None, &pathway).expect("a provider-scoped key");

        let opts = db.connect_options();
        let mut first_conn = PgConnection::connect_with(&opts).await.unwrap();
        let mut first = first_conn.begin().await.unwrap();
        let (_, first_was_upsert, first_after) =
            import_upsert_on(&mut first, &key, &pathway, &MaybeAuthUser::default(), None)
                .await
                .expect("first upsert");
        assert!(!first_was_upsert, "the first import creates the row");

        let second = tokio::spawn({
            let (db, key, pathway) = (db.clone(), key.clone(), pathway.clone());
            async move {
                import_upsert(&db, &key, &pathway, &MaybeAuthUser::default(), None)
                    .await
                    .map(|(_, up)| up)
            }
        });

        let mut watcher = PgConnection::connect_with(&opts).await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() \
                   AND wait_event_type = 'Lock' AND wait_event = 'advisory' \
                   AND query ILIKE '%pg_advisory_xact_lock(hashtext%'",
            )
            .fetch_one(&mut watcher)
            .await
            .unwrap();
            if waiting > 0 || second.is_finished() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the second import neither blocked nor finished"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        first.commit().await.unwrap();
        first_after.run(&db).await;
        let second_was_upsert = second.await.unwrap().expect("second upsert");

        let rows: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM care_pathways \
             WHERE deleted_at IS NULL AND data ->> 'provider_id' = $1",
        )
        .bind(&provider)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(rows, 1, "two imports of one stable key must leave one row");
        assert!(
            second_was_upsert,
            "the second import upserts the first's row"
        );
    }
}
