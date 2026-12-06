//! Multi-replica search convergence acceptance test (`SEARCH-1`).
//!
//! Creates records via Replica A / PostgreSQL, catches up an independent
//! Replica B Tantivy index via [`SearchSynchronizer`], injects a search
//! sink failure, restarts Replica B from its persisted watermark, and
//! verifies convergence across creates, updates, and soft deletes.
//!
//! `#[ignore]`d — run with `DB_URL=… cargo test --test search_sync_db -- --ignored`.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tempfile::TempDir;
use worker_service::config::Config;
use worker_service::db::{AuditContext, PgWorkerRepository, WorkerRepository, create_connection};
use worker_service::metrics::METRICS;
use worker_service::models::{Gender, HumanName, Worker};
use worker_service::search::SearchEngine;
use worker_service::search_sync::{
    DEFAULT_FRESHNESS_TARGET, SearchIndexSink, SearchSyncConfig, SearchSynchronizer,
    SearchWatermark, save_watermark, watermark_path,
};

/// Fails every write, and records the thread the write ran on.
#[derive(Clone, Default)]
struct FailingSink(std::sync::Arc<std::sync::OnceLock<std::thread::ThreadId>>);

impl SearchIndexSink for FailingSink {
    fn apply_changes(
        &self,
        _upserts: &[Worker],
        _deletes: &[String],
    ) -> worker_service::Result<()> {
        let _ = self.0.set(std::thread::current().id());
        Err(worker_service::Error::Search(
            "simulated replica disk write failure".to_string(),
        ))
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn replica_catch_up_converges_across_create_update_failure_restart_and_delete() {
    let config = Config::from_env().expect("config");
    let db = create_connection(&config.database).await.expect("connect");
    let repo: Arc<dyn WorkerRepository> = Arc::new(PgWorkerRepository::new(db.clone()));

    let replica_a_dir = TempDir::new().expect("tempdir a");
    let replica_b_dir = TempDir::new().expect("tempdir b");
    let engine_a = Arc::new(SearchEngine::new(replica_a_dir.path()).expect("engine a"));
    let engine_b = Arc::new(SearchEngine::new(replica_b_dir.path()).expect("engine b"));

    let stamp = Utc::now().timestamp_micros();
    let alpha_family = format!("ReplicaAlpha{stamp}");
    let beta_family = format!("ReplicaBeta{stamp}");

    let mut worker = Worker::new(
        HumanName {
            use_type: None,
            family: alpha_family.clone(),
            given: vec!["Aneurin".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Male,
    );
    worker = repo
        .create(&worker, &AuditContext::default())
        .await
        .expect("create worker");
    engine_a.index_worker(&worker).expect("index on replica a");

    let worker_id = worker.id;
    let id_str = worker_id.to_string();

    let b_sync_cfg = SearchSyncConfig {
        index_path: replica_b_dir.path().to_path_buf(),
        poll_interval: Duration::from_secs(1),
        batch_size: 200,
    };

    // Cold-start Replica B reports pending work before syncing, then catches up.
    let mut sync_b = SearchSynchronizer::new(
        db.clone(),
        repo.clone(),
        engine_b.clone(),
        b_sync_cfg.clone(),
    );
    let cold_lag = sync_b.refresh_lag_metrics().await.expect("cold lag");
    assert!(cold_lag.pending_records >= 1);

    sync_b
        .sync_until_caught_up()
        .await
        .expect("initial catch-up");
    assert_eq!(
        engine_b.search(&alpha_family, 10).expect("search b alpha"),
        vec![id_str.clone()]
    );
    assert!(watermark_path(replica_b_dir.path()).exists());
    let synced_lag = sync_b.refresh_lag_metrics().await.expect("synced lag");
    assert_eq!(synced_lag.pending_records, 0);
    assert!(synced_lag.lag_seconds.abs() < f64::EPSILON);

    let watermark_before_failure = sync_b.watermark().expect("watermark saved");

    // Update the record via PostgreSQL + Replica A, then fail Replica B's sink.
    worker.name.family.clone_from(&beta_family);
    worker = repo
        .update(&worker, &AuditContext::default())
        .await
        .expect("update worker");
    engine_a.index_worker(&worker).expect("update replica a");

    let failures_before = METRICS.worker_search_index_failures_total.get();
    let sink = FailingSink::default();
    let mut failing_sync_b =
        SearchSynchronizer::new(db.clone(), repo.clone(), sink.clone(), b_sync_cfg.clone());
    assert!(
        failing_sync_b.sync_once().await.is_err(),
        "simulated sink failure must fail sync_once"
    );
    // The tests' runtime has one thread, so a write on it would stall every
    // task, the one returning a database connection included.
    assert_ne!(
        sink.0.get(),
        Some(&std::thread::current().id()),
        "the index write blocked the async runtime"
    );
    assert!(
        METRICS.worker_search_index_failures_total.get() > failures_before,
        "failure counter must increment"
    );
    assert_eq!(
        worker_service::search_sync::load_watermark(replica_b_dir.path()),
        Some(watermark_before_failure),
        "failed sync must not advance persisted watermark"
    );

    // Restart Replica B from disk watermark with its real engine and catch up.
    let mut restarted_sync_b =
        SearchSynchronizer::new(db.clone(), repo.clone(), engine_b.clone(), b_sync_cfg);
    restarted_sync_b
        .sync_until_caught_up()
        .await
        .expect("restart catch-up");
    assert!(
        engine_b
            .search(&alpha_family, 10)
            .expect("search old name")
            .is_empty(),
        "stale family name must be replaced on update"
    );
    assert_eq!(
        engine_b.search(&beta_family, 10).expect("search new name"),
        vec![id_str]
    );
    assert_eq!(
        restarted_sync_b
            .refresh_lag_metrics()
            .await
            .expect("lag after update")
            .pending_records,
        0
    );

    // Soft-delete propagates cleanly and removes the document from Replica B.
    repo.delete(&worker_id, &AuditContext::default())
        .await
        .expect("soft-delete worker");
    restarted_sync_b
        .sync_until_caught_up()
        .await
        .expect("delete catch-up");
    assert!(
        engine_b
            .search(&beta_family, 10)
            .expect("search after delete")
            .is_empty()
    );
    assert_eq!(
        restarted_sync_b
            .refresh_lag_metrics()
            .await
            .expect("lag after delete")
            .pending_records,
        0
    );

    // Clean up test row from shared Postgres database.
    sqlx::query("DELETE FROM workers WHERE id = $1")
        .bind(worker_id)
        .execute(&db)
        .await
        .expect("cleanup test worker");
}

fn family(name: &str) -> Worker {
    Worker::new(
        HumanName {
            use_type: None,
            family: name.to_string(),
            given: vec!["Test".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    )
}

fn replica(
    db: &sqlx::PgPool,
    dir: &TempDir,
    engine: &Arc<SearchEngine>,
) -> SearchSynchronizer<Arc<SearchEngine>> {
    SearchSynchronizer::new(
        db.clone(),
        Arc::new(PgWorkerRepository::new(db.clone())),
        engine.clone(),
        SearchSyncConfig {
            index_path: dir.path().to_path_buf(),
            poll_interval: Duration::from_secs(1),
            batch_size: 200,
        },
    )
}

/// Touch `ids` in one statement, so they share one `updated_at`.
async fn touch(db: impl sqlx::PgExecutor<'_>, ids: &[uuid::Uuid]) {
    sqlx::query("UPDATE workers SET active = active WHERE id = ANY($1)")
        .bind(ids)
        .execute(db)
        .await
        .unwrap();
}

async fn setup() -> (sqlx::PgPool, PgWorkerRepository) {
    let config = Config::from_env().expect("config");
    let db = create_connection(&config.database).await.expect("connect");
    (db.clone(), PgWorkerRepository::new(db))
}

async fn remove(db: &sqlx::PgPool, ids: &[uuid::Uuid]) {
    sqlx::query("DELETE FROM workers WHERE id = ANY($1)")
        .bind(ids)
        .execute(db)
        .await
        .unwrap();
}

/// AUD-C4: more than two batches of rows at one instant are all indexed,
/// including across a restart part of the way through.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn catch_up_pages_through_rows_that_share_a_timestamp() {
    let (db, repo) = setup().await;
    let name = format!("Samestamp{}", Utc::now().timestamp_micros());
    let dir = TempDir::new().unwrap();
    let engine = Arc::new(SearchEngine::new(dir.path()).unwrap());
    replica(&db, &dir, &engine)
        .sync_until_caught_up()
        .await
        .unwrap();

    let mut ids = Vec::new();
    for _ in 0..401 {
        let created = repo
            .create(&family(&name), &AuditContext::default())
            .await
            .unwrap();
        ids.push(created.id);
    }
    touch(&db, &ids).await;

    // One page, then a restart from the saved watermark.
    replica(&db, &dir, &engine).sync_once().await.unwrap();
    let first_page = engine.search(&name, 1_000).unwrap().len();
    let rest = replica(&db, &dir, &engine)
        .sync_until_caught_up()
        .await
        .unwrap();

    let found = engine.search(&name, 1_000).unwrap().len();
    remove(&db, &ids).await;
    assert_eq!(first_page, 200);
    assert_eq!(found, 401);
    assert_eq!(rest.fetched, 201, "the restart resumed, not rescanned");
}

/// A watermark from another database history is discarded, not trusted.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_watermark_ahead_of_the_database_rebuilds() {
    let (db, repo) = setup().await;
    let name = format!("Restored{}", Utc::now().timestamp_micros());
    let created = repo
        .create(&family(&name), &AuditContext::default())
        .await
        .unwrap();
    let dir = TempDir::new().unwrap();
    let engine = Arc::new(SearchEngine::new(dir.path()).unwrap());
    save_watermark(
        dir.path(),
        SearchWatermark {
            xid: i64::MAX,
            id: uuid::Uuid::nil(),
        },
    )
    .unwrap();

    replica(&db, &dir, &engine)
        .sync_until_caught_up()
        .await
        .unwrap();

    let found = engine.search(&name, 10).unwrap();
    remove(&db, &[created.id]).await;
    assert_eq!(found, vec![created.id.to_string()]);
}

/// AUD-C4: a change that commits long after it was stamped is still picked up.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn catch_up_sees_a_change_that_commits_late() {
    let (db, repo) = setup().await;
    let stamp = Utc::now().timestamp_micros();
    let (slow_name, fast_name) = (format!("Slow{stamp}"), format!("Fast{stamp}"));
    let slow = repo
        .create(&family("Before"), &AuditContext::default())
        .await
        .unwrap();
    let dir = TempDir::new().unwrap();
    let engine = Arc::new(SearchEngine::new(dir.path()).unwrap());
    let mut sync = replica(&db, &dir, &engine);
    sync.sync_until_caught_up().await.unwrap();

    let mut late = db.begin().await.unwrap();
    sqlx::query("UPDATE worker_names SET family = $2 WHERE worker_id = $1")
        .bind(slow.id)
        .bind(&slow_name)
        .execute(&mut *late)
        .await
        .unwrap();
    touch(&mut *late, &[slow.id]).await;
    // Longer than any window a timestamp-based catch-up would re-scan.
    tokio::time::sleep(DEFAULT_FRESHNESS_TARGET + Duration::from_secs(1)).await;
    let fast = repo
        .create(&family(&fast_name), &AuditContext::default())
        .await
        .unwrap();
    sync.sync_until_caught_up().await.unwrap();
    late.commit().await.unwrap();
    sync.sync_until_caught_up().await.unwrap();

    let found = engine.search(&slow_name, 10).unwrap();
    let lag = sync.refresh_lag_metrics().await.unwrap();
    remove(&db, &[slow.id, fast.id]).await;
    assert_eq!(found, vec![slow.id.to_string()], "lag {lag:?}");
}

/// A logical restore keeps the source cluster's transaction ids, which this
/// one has not reached; those rows are still indexed, and `workers` is not
/// rewritten to do it.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn changes_restored_from_another_cluster_are_indexed() {
    let (db, repo) = setup().await;
    let name = format!("Foreign{}", Utc::now().timestamp_micros());
    let created = repo
        .create(&family(&name), &AuditContext::default())
        .await
        .unwrap();
    sqlx::query("UPDATE worker_search_changes SET change_xid = $2 WHERE worker_id = $1")
        .bind(created.id)
        .bind(1_i64 << 50)
        .execute(&db)
        .await
        .unwrap();
    let stamped = "SELECT updated_at FROM workers WHERE id = $1";
    let before: chrono::DateTime<Utc> = sqlx::query_scalar(stamped)
        .bind(created.id)
        .fetch_one(&db)
        .await
        .unwrap();
    let dir = TempDir::new().unwrap();
    let engine = Arc::new(SearchEngine::new(dir.path()).unwrap());

    let mut sync = replica(&db, &dir, &engine);
    sync.sync_until_caught_up().await.unwrap();

    let found = engine.search(&name, 10).unwrap();
    let after: chrono::DateTime<Utc> = sqlx::query_scalar(stamped)
        .bind(created.id)
        .fetch_one(&db)
        .await
        .unwrap();
    let pending = sync.refresh_lag_metrics().await.unwrap().pending_records;
    remove(&db, &[created.id]).await;
    assert_eq!(found, vec![created.id.to_string()]);
    assert_eq!(pending, 0);
    assert_eq!(after, before);
}

/// Inactive is not deleted: the write handlers keep such a worker searchable,
/// so catch-up does too.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn catch_up_keeps_an_inactive_worker_searchable() {
    let config = Config::from_env().expect("config");
    let db = create_connection(&config.database).await.expect("connect");
    let repo = PgWorkerRepository::new(db.clone());
    let name = format!("Dormant{}", Utc::now().timestamp_micros());
    let mut record = family(&name);
    record.active = false;
    let created = repo
        .create(&record, &AuditContext::default())
        .await
        .expect("create worker");
    let dir = TempDir::new().unwrap();
    let engine = Arc::new(SearchEngine::new(dir.path()).unwrap());

    replica(&db, &dir, &engine)
        .sync_until_caught_up()
        .await
        .unwrap();
    let found = engine.search(&name, 10).unwrap();

    remove(&db, &[created.id]).await;
    assert_eq!(found, vec![created.id.to_string()]);
}
