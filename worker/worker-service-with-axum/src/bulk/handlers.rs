//! REST handlers for worker bulk export and job status (`NW-14`, `agents/share/bulk-import-export.md` §4).

use std::collections::BTreeMap;

use authentication_verifier::Action;
use axa::AppContext;
use axa::extract::{Json, Path, Query};
use axa::worker::BackgroundWorker;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api::rest::AppState;
use crate::api::rest::auth::{MaybeAuthUser, authorize_record};
use crate::api::{ApiProblem, ok};
use crate::bulk::pipeline::{CallerSnapshot, ExportAccessSnapshot, export_requires_elevation};
use crate::bulk::worker::{BulkJobArgs, BulkJobWorker};
use crate::bulk::{BulkFormat, BulkKind, MaskingProfile};
use crate::compliance::disclosure::AccessContext;
use crate::db::bulk_jobs::{self, NewBulkJob};

/// `202 Accepted` body for a submitted bulk job.
#[derive(Debug, Serialize, ToSchema)]
pub struct JobAccepted {
    /// Identifier of the queued `bulk_jobs` row.
    pub job_id: Uuid,
}

/// Request body for `POST /api/workers/export`.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct ExportRequest {
    /// Output format (`jsonl` default, `csv`, or `tsv`).
    #[serde(default)]
    pub format: Option<String>,
    /// Optional free-text search filter across workers.
    #[serde(default)]
    pub q: Option<String>,
    /// Max rows scanned from the repository (clamped to `MAX_EXPORT_ROWS`).
    #[serde(default)]
    pub limit: Option<u64>,
    /// Starting offset.
    #[serde(default)]
    pub offset: Option<u64>,
    /// Masking profile (`masked` default, or `full`, which requires elevated authorisation).
    #[serde(default)]
    pub masking_profile: Option<String>,
    /// Include inactive and soft-deleted workers (`false` default; `true` requires elevation).
    #[serde(default)]
    pub include_soft_deleted: Option<bool>,
}

/// Public bulk job status view (`GET /api/workers/export/{id}`, `GET /api/workers/bulk-jobs`).
#[derive(Debug, Serialize, ToSchema)]
pub struct BulkJobView {
    /// The job identifier.
    pub id: Uuid,
    /// `export` (or `import`).
    pub kind: String,
    /// Entity name (`worker`).
    pub entity: String,
    /// Output format token (`jsonl` | `csv` | `tsv`).
    pub format: String,
    /// Lifecycle status (`queued` | `running` | `completed` | `failed`).
    pub status: String,
    /// Total exported rows once completed.
    pub rows_total: Option<i64>,
    /// Rows processed so far.
    pub rows_processed: i64,
    /// Export output artifact reference (`download_url` alias).
    pub download_url: Option<String>,
    /// Per-row error-report reference, if any.
    pub errors_url: Option<String>,
}

impl From<bulk_jobs::Model> for BulkJobView {
    fn from(m: bulk_jobs::Model) -> Self {
        Self {
            id: m.id,
            kind: m.kind,
            entity: m.entity,
            format: m.format,
            status: m.status,
            rows_total: m.rows_total,
            rows_processed: m.rows_processed,
            download_url: m.result_url,
            errors_url: m.error_report_url,
        }
    }
}

/// Query parameters for `GET /api/workers/bulk-jobs`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ListQuery {
    /// Max jobs returned (default 50, max 500).
    #[serde(default)]
    pub limit: Option<u64>,
}

fn parse_format(format: Option<&str>) -> Result<BulkFormat, ApiProblem> {
    match format {
        None => Ok(BulkFormat::Jsonl),
        Some(f) => BulkFormat::parse(f).ok_or_else(|| {
            ApiProblem::new(
                "unsupported_format",
                format!("format '{f}' is not supported; use 'jsonl', 'csv', or 'tsv'"),
            )
        }),
    }
}

fn actor_of(caller: &MaybeAuthUser) -> Option<String> {
    caller.claims().map(|c| c.sub.clone())
}

fn idempotency_key_of(headers: &HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

fn artifact_expired(expires_at: Option<time::OffsetDateTime>, now: time::OffsetDateTime) -> bool {
    expires_at.is_some_and(|exp| now >= exp)
}

fn job_is_expired(job: &bulk_jobs::Model, now: time::OffsetDateTime) -> bool {
    artifact_expired(job.expires_at, now)
}

fn is_job_owner(caller_sub: &str, job_actor: Option<&str>) -> bool {
    job_actor == Some(caller_sub)
}

fn caller_may_view_job(caller: &MaybeAuthUser, job: &bulk_jobs::Model) -> bool {
    let Some(claims) = caller.claims() else {
        return true;
    };
    is_job_owner(&claims.sub, job.actor.as_deref())
        || authorize_record(caller, Action::Destructive, &BTreeMap::new()).is_ok()
}

/// `POST /api/workers/export` — enqueue a masked/audited workforce export job (`202`).
#[utoipa::path(
    post,
    path = "/api/workers/export",
    tag = "bulk",
    request_body = ExportRequest,
    responses(
        (status = 202, description = "Export job accepted", body = JobAccepted),
        (status = 400, description = "Bad request / unsupported format or masking profile"),
        (status = 401, description = "Missing bearer token"),
        (status = 403, description = "Insufficient permissions for elevated export"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn export_worker(
    State(state): State<AppState>,
    State(ctx): State<AppContext>,
    caller: MaybeAuthUser,
    access: AccessContext,
    headers: HeaderMap,
    Json(req): Json<ExportRequest>,
) -> impl IntoResponse {
    let idempotency_key = idempotency_key_of(&headers);
    let format = match parse_format(req.format.as_deref()) {
        Ok(f) => f,
        Err(refusal) => return refusal.respond(StatusCode::BAD_REQUEST),
    };

    let masking_profile = match req.masking_profile.as_deref() {
        None => MaskingProfile::Masked,
        Some(s) => match MaskingProfile::parse(s) {
            Some(p) => p,
            None => {
                return ApiProblem::new(
                    "unsupported_masking_profile",
                    format!("masking_profile '{s}' is not supported; use 'masked' or 'full'"),
                )
                .respond(StatusCode::BAD_REQUEST);
            }
        },
    };
    let include_soft_deleted = req.include_soft_deleted.unwrap_or(false);

    if export_requires_elevation(masking_profile, include_soft_deleted)
        && let Err((status, msg)) = authorize_record(&caller, Action::Destructive, &BTreeMap::new())
    {
        let code = if status == StatusCode::UNAUTHORIZED {
            "UNAUTHORIZED"
        } else {
            "FORBIDDEN"
        };
        return ApiProblem::new(code, msg).respond(status);
    }

    let mut params = serde_json::Map::new();
    if let Some(q) = req.q {
        params.insert("q".to_string(), serde_json::Value::String(q));
    }
    if let Some(limit) = req.limit {
        params.insert("limit".to_string(), serde_json::json!(limit));
    }
    if let Some(offset) = req.offset {
        params.insert("offset".to_string(), serde_json::json!(offset));
    }
    params.insert(
        "masking_profile".to_string(),
        serde_json::Value::String(masking_profile.as_str().to_string()),
    );
    params.insert(
        "include_soft_deleted".to_string(),
        serde_json::json!(include_soft_deleted),
    );
    if let Some(claims) = caller.claims() {
        params.insert(
            "caller".to_string(),
            serde_json::to_value(CallerSnapshot::from_claims(claims))
                .unwrap_or(serde_json::Value::Null),
        );
    }
    params.insert(
        "access".to_string(),
        serde_json::to_value(ExportAccessSnapshot::from_access(&access))
            .unwrap_or(serde_json::Value::Null),
    );

    let created = bulk_jobs::create_or_get_idempotent(
        &state.db,
        NewBulkJob::export(format, serde_json::Value::Object(params), actor_of(&caller))
            .with_idempotency_key(idempotency_key),
    )
    .await;

    match created {
        Ok((job, true)) => ok(StatusCode::ACCEPTED, JobAccepted { job_id: job.id }),
        Ok((job, false)) => {
            match BulkJobWorker::perform_later(&ctx, BulkJobArgs { job_id: job.id }).await {
                Ok(_job_ref) => ok(StatusCode::ACCEPTED, JobAccepted { job_id: job.id }),
                Err(e) => ApiProblem::new("bulk_enqueue_failed", e.to_string())
                    .respond(StatusCode::INTERNAL_SERVER_ERROR),
            }
        }
        Err(e) => ApiProblem::new("database_error", e.to_string())
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// `GET /api/workers/export/{id}` — export job status and `download_url`.
#[utoipa::path(
    get,
    path = "/api/workers/export/{id}",
    tag = "bulk",
    params(("id" = Uuid, Path, description = "Bulk job id")),
    responses(
        (status = 200, description = "Export job status", body = BulkJobView),
        (status = 404, description = "Job not found")
    )
)]
pub async fn get_export_job(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    job_status(&state, &caller, id, Some(BulkKind::Export)).await
}

/// `GET /api/workers/bulk-jobs/{id}` — status of a single bulk job by id.
#[utoipa::path(
    get,
    path = "/api/workers/bulk-jobs/{id}",
    tag = "bulk",
    params(("id" = Uuid, Path, description = "Bulk job id")),
    responses(
        (status = 200, description = "Bulk job status", body = BulkJobView),
        (status = 404, description = "Job not found")
    )
)]
pub async fn get_bulk_job(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    job_status(&state, &caller, id, None).await
}

async fn job_status(
    state: &AppState,
    caller: &MaybeAuthUser,
    id: Uuid,
    expect: Option<BulkKind>,
) -> Response {
    let not_found = || {
        let label = expect.map_or("bulk", BulkKind::as_str);
        ApiProblem::new("not_found", format!("{label} job '{id}' not found"))
            .respond(StatusCode::NOT_FOUND)
    };
    match bulk_jobs::find_by_id(&state.db, id).await {
        Ok(Some(job))
            if expect.is_none_or(|k| job.kind == k.as_str())
                && caller_may_view_job(caller, &job)
                && !job_is_expired(&job, time::OffsetDateTime::now_utc()) =>
        {
            ok(StatusCode::OK, BulkJobView::from(job))
        }
        Ok(_) => not_found(),
        Err(e) => ApiProblem::new("database_error", e.to_string())
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// `GET /api/workers/bulk-jobs` — list visible, non-expired recent bulk jobs.
#[utoipa::path(
    get,
    path = "/api/workers/bulk-jobs",
    tag = "bulk",
    responses((status = 200, description = "Recent bulk jobs", body = [BulkJobView]))
)]
pub async fn list_bulk_jobs(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let limit = q.limit.unwrap_or(50).min(500);
    let now = time::OffsetDateTime::now_utc();
    match bulk_jobs::list_recent(&state.db, limit).await {
        Ok(jobs) => {
            let views: Vec<BulkJobView> = jobs
                .into_iter()
                .filter(|job| caller_may_view_job(&caller, job) && !job_is_expired(job, now))
                .map(BulkJobView::from)
                .collect();
            ok(StatusCode::OK, views)
        }
        Err(e) => ApiProblem::new("database_error", e.to_string())
            .respond(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[cfg(test)]
mod tests {
    use super::{artifact_expired, is_job_owner, parse_format};
    use crate::bulk::BulkFormat;

    #[test]
    fn parse_format_accepts_jsonl_csv_and_tsv() {
        assert_eq!(parse_format(None).unwrap(), BulkFormat::Jsonl);
        assert_eq!(parse_format(Some("jsonl")).unwrap(), BulkFormat::Jsonl);
        assert_eq!(parse_format(Some("csv")).unwrap(), BulkFormat::Csv);
        assert_eq!(parse_format(Some("tsv")).unwrap(), BulkFormat::Tsv);
        assert!(parse_format(Some("xml")).is_err());
    }

    #[test]
    fn artifact_expired_only_at_or_past_deadline() {
        let t0 = time::OffsetDateTime::UNIX_EPOCH;
        let deadline = t0 + time::Duration::seconds(100);
        assert!(!artifact_expired(
            Some(deadline),
            deadline - time::Duration::seconds(1)
        ));
        assert!(artifact_expired(Some(deadline), deadline));
        assert!(!artifact_expired(None, deadline));
    }

    #[test]
    fn is_job_owner_requires_exact_actor_match() {
        assert!(is_job_owner("actor-a", Some("actor-a")));
        assert!(!is_job_owner("actor-a", Some("actor-b")));
        assert!(!is_job_owner("actor-a", None));
    }
}
