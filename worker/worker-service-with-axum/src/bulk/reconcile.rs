//! Reconcile `bulk_jobs` with `axa_queue` so lost jobs become `failed`.

use std::time::Duration;

use axa::AppContext;
use axa::worker::BackgroundWorker;
use sqlx::PgPool;
use uuid::Uuid;

use crate::bulk::worker::{BulkJobArgs, BulkJobWorker};

const RECONCILE_INTERVAL: Duration = Duration::from_secs(300);

/// Grace period before a job with no queue row is marked lost (`15` minutes).
pub const ENQUEUE_GRACE_MINUTES: i32 = 15;

fn job_worker_name() -> String {
    <BulkJobWorker as BackgroundWorker<BulkJobArgs>>::class_name()
}

/// Move every lost `queued`/`running` job to `failed`, returning moved job ids.
///
/// # Errors
///
/// Returns an error if the database update fails.
pub async fn reconcile_lost(db: &PgPool) -> crate::Result<Vec<Uuid>> {
    let moved =
        crate::db::bulk_jobs::mark_lost(db, &job_worker_name(), ENQUEUE_GRACE_MINUTES).await?;
    for id in &moved {
        tracing::error!(job_id = %id, "worker bulk job lost by queue; marked failed");
    }
    Ok(moved)
}

async fn run(db: PgPool) {
    loop {
        if let Err(error) = reconcile_lost(&db).await {
            tracing::error!(%error, "could not reconcile worker bulk jobs");
        }
        tokio::time::sleep(RECONCILE_INTERVAL).await;
    }
}

/// Spawn the reconciliation loop when this process is serving the background queue.
pub fn spawn(ctx: &AppContext, serving_queue: bool) {
    if serving_queue && ctx.queue_provider.is_some() {
        tokio::spawn(run(ctx.db.clone()));
    }
}
