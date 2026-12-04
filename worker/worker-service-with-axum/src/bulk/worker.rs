//! `axa` `BackgroundWorker` draining worker bulk export jobs (`NW-14`, SEC-B8).

use axa::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::rest::{AppState, auth};
use crate::bulk::pipeline::{
    CallerSnapshot, ExportAccessSnapshot, ExportOutcome, ExportParams, clamp_export_limit,
    stream_export_to_store,
};
use crate::bulk::{BulkFormat, BulkKind, JobStatus, MaskingProfile};
use crate::compliance::disclosure::AccessContext;
use crate::db::audit::AuditActor;
use crate::db::bulk_jobs;
use crate::models::Worker;

/// The axa background worker executing one `bulk_jobs` row.
pub struct BulkJobWorker {
    /// Shared axa application context.
    pub ctx: AppContext,
}

/// Queue payload identifying the `bulk_jobs.id` to run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BulkJobArgs {
    /// The job UUID.
    pub job_id: Uuid,
}

#[async_trait]
impl BackgroundWorker<BulkJobArgs> for BulkJobWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: BulkJobArgs) -> Result<()> {
        run_bulk_job(&self.ctx, args.job_id)
            .await
            .map_err(|e| axa::Error::string(&e.to_string()))
    }
}

/// Drain one worker bulk export job end-to-end.
///
/// Writes the output artifact incrementally, writes the mandatory `EXPORT` audit
/// log entry (`WorkerBulkExport`) **before** marking the job `completed` (`SEC-B8`),
/// and marks the job `failed` (cleaning up any uploaded artifact) if any step fails.
///
/// # Errors
///
/// Returns an error if `AppState` or the job row is missing, the job kind is not
/// `export`, artifact streaming fails, or audit/job persistence fails.
pub async fn run_bulk_job(ctx: &AppContext, job_id: Uuid) -> crate::Result<()> {
    let state = ctx
        .shared_store
        .get::<AppState>()
        .ok_or_else(|| crate::Error::Internal("AppState missing from shared store".to_string()))?;

    let job = bulk_jobs::find_by_id(&state.db, job_id)
        .await?
        .ok_or_else(|| crate::Error::Internal(format!("bulk job {job_id} not found")))?;

    bulk_jobs::set_status(&state.db, job_id, JobStatus::Running).await?;

    let result = match BulkKind::parse(&job.kind) {
        Some(BulkKind::Export) => run_export(&state, &job).await,
        Some(BulkKind::Import) => Err(crate::Error::Validation(
            "bulk import is not enabled on worker-service; export only (NW-14)".to_string(),
        )),
        None => Err(crate::Error::Internal(format!(
            "unknown bulk job kind: {}",
            job.kind
        ))),
    };

    if let Err(ref e) = result {
        tracing::error!("worker bulk job {job_id} failed: {e}");
        let _ = bulk_jobs::set_status(&state.db, job_id, JobStatus::Failed).await;
    }
    result
}

async fn run_export(state: &AppState, job: &bulk_jobs::Model) -> crate::Result<()> {
    let params = export_params_from_json(&job.params, &job.format);
    let artifact_key = format!("jobs/{}/export.{}", job.id, params.format.as_str());
    let abac_claims = params.caller.as_ref().map(CallerSnapshot::to_abac_claims);
    let enforce_auth = auth::require_auth();

    let (result_url, outcome) = stream_export_to_store(
        state.worker_repository.as_ref(),
        Some(&state.search_engine),
        state.bulk_store.as_ref(),
        &artifact_key,
        &params,
        |worker: &Worker| {
            if !enforce_auth {
                return Some(Vec::new());
            }
            let claims = abac_claims.as_ref()?;
            auth::read_visibility_for_claims(claims, worker)
        },
    )
    .await?;

    // SEC-B8: audit gates delivery — record EXPORT before exposing download_url.
    if let Err(e) = audit_export(state, job, &params, outcome).await {
        let _ = state.bulk_store.delete(&result_url).await;
        return Err(e);
    }

    bulk_jobs::finish_export(&state.db, job.id, outcome.rows_exported, result_url).await
}

pub(crate) fn export_params_from_json(
    params: &serde_json::Value,
    job_format: &str,
) -> ExportParams {
    let defaults = ExportParams::default();
    let caller = params
        .get("caller")
        .cloned()
        .and_then(|v| serde_json::from_value::<CallerSnapshot>(v).ok());
    let access = params
        .get("access")
        .cloned()
        .and_then(|v| serde_json::from_value::<ExportAccessSnapshot>(v).ok());
    ExportParams {
        query: params
            .get("q")
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string),
        limit: clamp_export_limit(
            params
                .get("limit")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(defaults.limit),
        ),
        offset: params
            .get("offset")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(defaults.offset),
        masking_profile: params
            .get("masking_profile")
            .and_then(serde_json::Value::as_str)
            .and_then(MaskingProfile::parse)
            .unwrap_or(defaults.masking_profile),
        include_soft_deleted: params
            .get("include_soft_deleted")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(defaults.include_soft_deleted),
        format: BulkFormat::parse(job_format).unwrap_or(defaults.format),
        caller,
        access,
    }
}

pub(crate) fn export_audit_summary(
    format: &str,
    actor: Option<&str>,
    params: &ExportParams,
    outcome: ExportOutcome,
) -> serde_json::Value {
    let access_ctx = params.access.as_ref().map_or_else(
        AccessContext::internal,
        ExportAccessSnapshot::to_access_context,
    );
    serde_json::json!({
        "kind": "export",
        "format": format,
        "actor": actor,
        "filter": {
            "q": params.query,
            "limit": params.limit,
            "offset": params.offset,
        },
        "masking_profile": params.masking_profile.as_str(),
        "include_soft_deleted": params.include_soft_deleted,
        "rows_total": outcome.rows_exported,
        "rows_omitted_by_abac": outcome.rows_omitted_by_abac,
        "access_context": access_ctx.to_json(),
    })
}

async fn audit_export(
    state: &AppState,
    job: &bulk_jobs::Model,
    params: &ExportParams,
    outcome: ExportOutcome,
) -> crate::Result<()> {
    let user_id = job.actor.as_deref().or(Some("system"));
    let ip_address = params.access.as_ref().and_then(|a| a.client_ip.as_deref());
    let actor = AuditActor {
        user_id,
        ip_address,
        user_agent: None,
    };
    let summary = export_audit_summary(&job.format, job.actor.as_deref(), params, outcome);
    state
        .audit_log
        .log_export("WorkerBulkExport", job.id, summary, &actor)
        .await
}

#[cfg(test)]
mod tests {
    use super::{export_audit_summary, export_params_from_json};
    use crate::bulk::pipeline::{
        CallerSnapshot, ExportAccessSnapshot, ExportOutcome, ExportParams,
    };
    use crate::bulk::{BulkFormat, MaskingProfile};
    use std::collections::BTreeMap;

    #[test]
    fn export_params_round_trip_snapshots_and_clamp_limit() {
        let mut attrs = BTreeMap::new();
        attrs.insert("access".to_string(), vec!["admin".to_string()]);
        let raw = serde_json::json!({
            "q": "Jones",
            "limit": 5_000_000u64,
            "offset": 10,
            "masking_profile": "full",
            "include_soft_deleted": true,
            "caller": CallerSnapshot {
                sub: "hr-admin-1".to_string(),
                attrs,
            },
            "access": ExportAccessSnapshot {
                purpose: "legal".to_string(),
                recipient: Some("nhs-wales-exit".to_string()),
                destination: Some("uk-west".to_string()),
                client_ip: Some("198.51.100.7".to_string()),
            },
        });
        let parsed = export_params_from_json(&raw, "csv");
        assert_eq!(parsed.query.as_deref(), Some("Jones"));
        assert_eq!(parsed.limit, crate::bulk::MAX_EXPORT_ROWS);
        assert_eq!(parsed.offset, 10);
        assert_eq!(parsed.masking_profile, MaskingProfile::Full);
        assert!(parsed.include_soft_deleted);
        assert_eq!(parsed.format, BulkFormat::Csv);
        assert_eq!(parsed.caller.unwrap().sub, "hr-admin-1");
        assert_eq!(parsed.access.unwrap().purpose, "legal");
    }

    #[test]
    fn export_audit_summary_carries_compliance_metadata_even_for_zero_rows() {
        let params = ExportParams {
            format: BulkFormat::Tsv,
            masking_profile: MaskingProfile::Masked,
            access: Some(ExportAccessSnapshot {
                purpose: "care".to_string(),
                recipient: None,
                destination: None,
                client_ip: None,
            }),
            ..ExportParams::default()
        };
        let json = export_audit_summary(
            "tsv",
            Some("user-1"),
            &params,
            ExportOutcome {
                rows_exported: 0,
                rows_omitted_by_abac: 2,
            },
        );
        assert_eq!(json["kind"], "export");
        assert_eq!(json["format"], "tsv");
        assert_eq!(json["actor"], "user-1");
        assert_eq!(json["rows_total"], 0);
        assert_eq!(json["rows_omitted_by_abac"], 2);
        assert_eq!(json["access_context"]["purpose_of_use"], "care");
    }
}
