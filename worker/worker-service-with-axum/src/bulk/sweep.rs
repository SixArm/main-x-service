//! Physical artifact deletion sweep for expired worker bulk jobs (`SEC-B4`).

use time::OffsetDateTime;

use crate::Result;
use crate::bulk::store::ArtifactStore;
use crate::db::bulk_jobs::{self, Model};

/// Pure eligibility rule matching `bulk::handlers::artifact_expired`.
#[must_use]
pub fn job_needs_sweep(
    expires_at: Option<OffsetDateTime>,
    artifact_deleted_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    artifact_deleted_at.is_none() && expires_at.is_some_and(|exp| now >= exp)
}

/// Outcome counts of one [`sweep`] pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SweepOutcome {
    /// Expired, unswept jobs inspected this pass.
    pub jobs_examined: u64,
    /// Jobs whose artifacts were deleted and `artifact_deleted_at` was stamped.
    pub jobs_swept: u64,
    /// Jobs where deletion or database update failed (retried next pass).
    pub jobs_failed: u64,
}

async fn delete_job_artifacts(store: &dyn ArtifactStore, job: &Model) -> Result<()> {
    for reference in [&job.input_url, &job.result_url, &job.error_report_url]
        .into_iter()
        .flatten()
    {
        store.delete(reference).await?;
    }
    Ok(())
}

/// Delete expired bulk export artifacts up to `limit` jobs and stamp `artifact_deleted_at`.
///
/// # Errors
///
/// Returns an error only if listing candidates fails; per-job failures are
/// counted in [`SweepOutcome::jobs_failed`] and retried later.
pub async fn sweep(
    db: &sqlx::PgPool,
    store: &dyn ArtifactStore,
    limit: u64,
) -> Result<SweepOutcome> {
    let now = OffsetDateTime::now_utc();
    let candidates = bulk_jobs::list_artifact_sweep_candidates(db, now, limit).await?;
    let mut outcome = SweepOutcome {
        jobs_examined: u64::try_from(candidates.len()).unwrap_or(u64::MAX),
        ..SweepOutcome::default()
    };
    for job in &candidates {
        match delete_job_artifacts(store, job).await {
            Ok(()) => match bulk_jobs::mark_artifact_deleted(db, job.id).await {
                Ok(()) => outcome.jobs_swept += 1,
                Err(e) => {
                    tracing::warn!(
                        "bulk job {}: artifacts deleted but failed to stamp artifact_deleted_at: {e}",
                        job.id
                    );
                    outcome.jobs_failed += 1;
                }
            },
            Err(e) => {
                tracing::warn!("bulk job {}: artifact sweep delete failed: {e}", job.id);
                outcome.jobs_failed += 1;
            }
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::job_needs_sweep;
    use time::{Duration, OffsetDateTime};

    #[test]
    fn job_needs_sweep_checks_deadline_and_not_yet_swept() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::seconds(100);
        let past = now - Duration::seconds(1);
        let future = now + Duration::seconds(1);
        assert!(job_needs_sweep(Some(past), None, now));
        assert!(job_needs_sweep(Some(now), None, now));
        assert!(!job_needs_sweep(Some(future), None, now));
        assert!(!job_needs_sweep(Some(past), Some(now), now));
        assert!(!job_needs_sweep(None, None, now));
    }
}
