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

#[cfg(test)]
mod db_tests {
    use super::*;
    use axa::queue::{Queue, QueueOptions};
    use serial_test::serial;

    use crate::bulk::BulkFormat;
    use crate::db::bulk_jobs::{self, NewBulkJob};

    /// A job whose worker died is left `needs_review` by axa, which runs it no
    /// more, so `bulk_jobs` must say `failed`.
    #[tokio::test]
    #[serial]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn a_job_lost_with_its_worker_moves_to_failed() {
        let url = std::env::var("DB_URL").expect("DB_URL must be set for DB tests");
        let db = PgPool::connect(&url).await.expect("connect to DB_URL");
        crate::db::MIGRATOR.run(&db).await.expect("run migrations");
        let queue = Queue::connect(&url, QueueOptions::default())
            .await
            .expect("connect the queue");

        let job = NewBulkJob::export(BulkFormat::Jsonl, serde_json::json!({}), None);
        let id = bulk_jobs::create(&db, job).await.expect("create job").id;
        let args = serde_json::to_value(BulkJobArgs { job_id: id }).expect("args serialize");
        queue
            .enqueue(&job_worker_name(), args)
            .await
            .expect("enqueue");
        // Claimed, then silent for two hours: its worker is gone.
        sqlx::query!(
            "UPDATE axa_queue SET status = 'running', attempts = 1, started_at = now(),
                 updated_at = now() - interval '2 hours'
             WHERE args->>'job_id' = $1",
            id.to_string(),
        )
        .execute(&db)
        .await
        .expect("statement runs");

        assert!(!reconcile_lost(&db).await.unwrap().contains(&id));
        queue.requeue_stale().await.expect("axa sweeps");

        assert!(reconcile_lost(&db).await.unwrap().contains(&id));
        let job = bulk_jobs::find_by_id(&db, id)
            .await
            .expect("query runs")
            .expect("job exists");
        assert_eq!(job.status, "failed");
    }
}
