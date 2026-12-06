//! Search catch-up against PostgreSQL (`tasks.md` AUD-G9).

use std::sync::Arc;
use std::time::Duration;

use care_pathway_matcher::CarePathway;
use care_pathway_service::metrics::Metrics;
use care_pathway_service::models::MIGRATOR;
use care_pathway_service::models::care_pathways::Model as PathwayModel;
use care_pathway_service::search::SearchEngine;
use care_pathway_service::search_sync::{
    SearchIndexSink, SearchSyncConfig, SearchSynchronizer, SearchWatermark, load_watermark,
    save_watermark,
};
use serde_json::json;
use sqlx::PgPool;
use tempfile::TempDir;
use uuid::Uuid;

/// Fails every write, and records the thread the write ran on.
#[derive(Clone, Default)]
struct FailingSink(std::sync::Arc<std::sync::OnceLock<std::thread::ThreadId>>);

impl SearchIndexSink for FailingSink {
    fn apply_changes(
        &self,
        _upserts: &[(Uuid, CarePathway)],
        _deletes: &[Uuid],
    ) -> care_pathway_service::search::Result<()> {
        let _ = self.0.set(std::thread::current().id());
        Err(axa::Error::Message("simulated disk failure".to_string()))
    }
}

async fn setup() -> PgPool {
    let url = std::env::var("DB_URL").expect("set DB_URL to a running PostgreSQL");
    let db = PgPool::connect(&url).await.expect("connect");
    MIGRATOR.run(&db).await.expect("migrate");
    db
}

fn named(name: &str) -> CarePathway {
    serde_json::from_value(json!({ "name": name })).expect("care_pathway")
}

fn config(dir: &TempDir) -> SearchSyncConfig {
    SearchSyncConfig {
        index_path: dir.path().to_path_buf(),
        poll_interval: Duration::from_secs(1),
        batch_size: 200,
    }
}

fn replica(
    db: &PgPool,
    dir: &TempDir,
    engine: &Arc<SearchEngine>,
) -> SearchSynchronizer<Arc<SearchEngine>> {
    SearchSynchronizer::new(db.clone(), engine.clone(), config(dir))
}

fn engine_in(dir: &TempDir) -> Arc<SearchEngine> {
    Arc::new(SearchEngine::new(dir.path()).expect("engine"))
}

/// A word unique to one test. Tantivy drops tokens of 40 bytes or more.
fn word(label: &str) -> String {
    let unique = Uuid::new_v4().simple().to_string();
    format!("{label}{}", &unique[..24])
}

/// Touch `pids` in one statement, so they share one transaction.
async fn touch(db: impl sqlx::PgExecutor<'_>, pids: &[Uuid]) {
    sqlx::query("UPDATE care_pathways SET name = name WHERE pid = ANY($1)")
        .bind(pids)
        .execute(db)
        .await
        .unwrap();
}

async fn remove(db: &PgPool, pids: &[Uuid]) {
    sqlx::query("DELETE FROM care_pathways WHERE pid = ANY($1)")
        .bind(pids)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn replica_catch_up_converges_across_create_update_failure_restart_and_delete() {
    let db = setup().await;
    let dir = TempDir::new().unwrap();
    let engine = engine_in(&dir);
    let (alpha, beta) = (word("Alpha"), word("Beta"));
    let row = PathwayModel::create(&db, &named(&alpha)).await.unwrap();
    let pid = row.pid;

    let mut sync = replica(&db, &dir, &engine);
    assert!(sync.refresh_lag_metrics().await.unwrap().pending_records >= 1);
    sync.sync_until_caught_up().await.unwrap();
    assert_eq!(engine.search(&alpha, 10).unwrap(), vec![pid.to_string()]);
    let lag = sync.refresh_lag_metrics().await.unwrap();
    assert_eq!(lag.pending_records, 0);
    assert!(lag.lag_seconds.abs() < f64::EPSILON);
    let saved = sync.watermark().expect("cursor saved");

    let row = row.update_data(&db, &named(&beta)).await.unwrap();
    let failures = || {
        Metrics::global()
            .care_pathway_search_index_failures_total
            .get()
    };
    let before = failures();
    let sink = FailingSink::default();
    let mut failing = SearchSynchronizer::new(db.clone(), sink.clone(), config(&dir));
    assert!(failing.sync_once().await.is_err());
    // The tests' runtime has one thread, so a write on it would stall every
    // task, the one returning a database connection included.
    assert_ne!(
        sink.0.get(),
        Some(&std::thread::current().id()),
        "the index write blocked the async runtime"
    );
    assert!(failures() > before, "the failure counter rises");
    assert_eq!(load_watermark(dir.path()), Some(saved), "cursor unmoved");

    let mut restarted = replica(&db, &dir, &engine);
    restarted.sync_until_caught_up().await.unwrap();
    assert!(
        engine.search(&alpha, 10).unwrap().is_empty(),
        "old name gone"
    );
    assert_eq!(engine.search(&beta, 10).unwrap(), vec![pid.to_string()]);

    row.soft_delete(&db).await.unwrap();
    restarted.sync_until_caught_up().await.unwrap();
    let found = engine.search(&beta, 10).unwrap();
    let pending = restarted
        .refresh_lag_metrics()
        .await
        .unwrap()
        .pending_records;
    remove(&db, &[pid]).await;
    assert!(found.is_empty());
    assert_eq!(pending, 0);
}

/// More than two batches of rows written by one transaction are all indexed,
/// including across a restart part of the way through.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn catch_up_pages_through_rows_written_by_one_transaction() {
    let db = setup().await;
    let name = word("Sametx");
    let dir = TempDir::new().unwrap();
    let engine = engine_in(&dir);
    replica(&db, &dir, &engine)
        .sync_until_caught_up()
        .await
        .unwrap();

    let mut pids = Vec::new();
    for _ in 0..401 {
        pids.push(PathwayModel::create(&db, &named(&name)).await.unwrap().pid);
    }
    touch(&db, &pids).await;

    replica(&db, &dir, &engine).sync_once().await.unwrap();
    let first_page = engine.search(&name, 1_000).unwrap().len();
    let rest = replica(&db, &dir, &engine)
        .sync_until_caught_up()
        .await
        .unwrap();

    let found = engine.search(&name, 1_000).unwrap().len();
    remove(&db, &pids).await;
    assert_eq!(first_page, 200);
    assert_eq!(found, 401);
    assert_eq!(rest.fetched, 201, "the restart resumed, not rescanned");
}

/// A cursor from another database history is discarded, not trusted.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_watermark_ahead_of_the_database_rebuilds() {
    let db = setup().await;
    let name = word("Restored");
    let pid = PathwayModel::create(&db, &named(&name)).await.unwrap().pid;
    let dir = TempDir::new().unwrap();
    let engine = engine_in(&dir);
    let ahead = SearchWatermark {
        xid: i64::MAX,
        id: Uuid::nil(),
    };
    save_watermark(dir.path(), ahead).unwrap();

    replica(&db, &dir, &engine)
        .sync_until_caught_up()
        .await
        .unwrap();

    let found = engine.search(&name, 10).unwrap();
    remove(&db, &[pid]).await;
    assert_eq!(found, vec![pid.to_string()]);
}

/// A change that commits long after it was stamped is still picked up.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn catch_up_sees_a_change_that_commits_late() {
    let db = setup().await;
    let (slow_name, fast_name) = (word("Slow"), word("Fast"));
    let slow = PathwayModel::create(&db, &named("Before"))
        .await
        .unwrap()
        .pid;
    let dir = TempDir::new().unwrap();
    let engine = engine_in(&dir);
    let mut sync = replica(&db, &dir, &engine);
    sync.sync_until_caught_up().await.unwrap();

    let mut late = db.begin().await.unwrap();
    sqlx::query(
        "UPDATE care_pathways SET data = jsonb_set(data, '{name}', to_jsonb($2::text))
         WHERE pid = $1",
    )
    .bind(slow)
    .bind(&slow_name)
    .execute(&mut *late)
    .await
    .unwrap();
    let fast = PathwayModel::create(&db, &named(&fast_name))
        .await
        .unwrap()
        .pid;
    sync.sync_until_caught_up().await.unwrap();
    late.commit().await.unwrap();
    sync.sync_until_caught_up().await.unwrap();

    let found = engine.search(&slow_name, 10).unwrap();
    let lag = sync.refresh_lag_metrics().await.unwrap();
    remove(&db, &[slow, fast]).await;
    assert_eq!(found, vec![slow.to_string()], "lag {lag:?}");
}

/// A logical restore keeps the source cluster's transaction ids, which this
/// one has not reached; those rows are still indexed.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn changes_restored_from_another_cluster_are_indexed() {
    let db = setup().await;
    let name = word("Foreign");
    let pid = PathwayModel::create(&db, &named(&name)).await.unwrap().pid;
    sqlx::query(
        "UPDATE care_pathway_search_changes SET change_xid = $2 WHERE care_pathway_pid = $1",
    )
    .bind(pid)
    .bind(1_i64 << 50)
    .execute(&db)
    .await
    .unwrap();
    let dir = TempDir::new().unwrap();
    let engine = engine_in(&dir);

    let mut sync = replica(&db, &dir, &engine);
    sync.sync_until_caught_up().await.unwrap();

    let found = engine.search(&name, 10).unwrap();
    let pending = sync.refresh_lag_metrics().await.unwrap().pending_records;
    remove(&db, &[pid]).await;
    assert_eq!(found, vec![pid.to_string()]);
    assert_eq!(pending, 0);
}

/// A payload that cannot be read is dropped from the index and does not hold
/// the cursor back.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn an_unreadable_payload_does_not_stall_catch_up() {
    let db = setup().await;
    let name = word("Unreadable");
    let pid = PathwayModel::create(&db, &named(&name)).await.unwrap().pid;
    let dir = TempDir::new().unwrap();
    let engine = engine_in(&dir);
    let mut sync = replica(&db, &dir, &engine);
    sync.sync_until_caught_up().await.unwrap();
    assert_eq!(engine.search(&name, 10).unwrap(), vec![pid.to_string()]);

    sqlx::query("UPDATE care_pathways SET data = '{\"name\": 5}'::jsonb WHERE pid = $1")
        .bind(pid)
        .execute(&db)
        .await
        .unwrap();
    let outcome = sync.sync_until_caught_up().await;

    let found = engine.search(&name, 10).unwrap();
    let pending = sync.refresh_lag_metrics().await.unwrap().pending_records;
    remove(&db, &[pid]).await;
    assert!(outcome.is_ok(), "{outcome:?}");
    assert!(found.is_empty());
    assert_eq!(pending, 0);
}
