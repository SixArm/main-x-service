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
use person_service::config::Config;
use person_service::db::{AuditContext, PersonRepository, PgPersonRepository, create_connection};
use person_service::metrics::METRICS;
use person_service::models::{Gender, HumanName, Person};
use person_service::search::SearchEngine;
use person_service::search_sync::{
    DEFAULT_LOOKBACK_WINDOW, SearchIndexSink, SearchSyncConfig, SearchSynchronizer, watermark_path,
};
use tempfile::TempDir;

struct FailingSink;

impl SearchIndexSink for FailingSink {
    fn apply_changes(
        &self,
        _upserts: &[Person],
        _deletes: &[String],
    ) -> person_service::Result<()> {
        Err(person_service::Error::Search(
            "simulated replica disk write failure".to_string(),
        ))
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn replica_catch_up_converges_across_create_update_failure_restart_and_delete() {
    let config = Config::from_env().expect("config");
    let db = create_connection(&config.database).await.expect("connect");
    let repo: Arc<dyn PersonRepository> = Arc::new(PgPersonRepository::new(db.clone()));

    let replica_a_dir = TempDir::new().expect("tempdir a");
    let replica_b_dir = TempDir::new().expect("tempdir b");
    let engine_a = Arc::new(SearchEngine::new(replica_a_dir.path()).expect("engine a"));
    let engine_b = Arc::new(SearchEngine::new(replica_b_dir.path()).expect("engine b"));

    let stamp = Utc::now().timestamp_micros();
    let alpha_family = format!("ReplicaAlpha{stamp}");
    let beta_family = format!("ReplicaBeta{stamp}");

    let mut person = Person::new(
        HumanName {
            use_type: None,
            family: alpha_family.clone(),
            given: vec!["Aneurin".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Male,
    );
    person = repo
        .create(&person, &AuditContext::default())
        .await
        .expect("create person");
    engine_a.index_person(&person).expect("index on replica a");

    let person_id = person.id;
    let id_str = person_id.to_string();

    let b_sync_cfg = SearchSyncConfig {
        index_path: replica_b_dir.path().to_path_buf(),
        poll_interval: Duration::from_secs(1),
        batch_size: 200,
        lookback_window: DEFAULT_LOOKBACK_WINDOW,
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
    person.name.family.clone_from(&beta_family);
    person = repo
        .update(&person, &AuditContext::default())
        .await
        .expect("update person");
    engine_a.index_person(&person).expect("update replica a");

    let failures_before = METRICS.person_search_index_failures_total.get();
    let mut failing_sync_b =
        SearchSynchronizer::new(db.clone(), repo.clone(), FailingSink, b_sync_cfg.clone());
    assert!(
        failing_sync_b.sync_once().await.is_err(),
        "simulated sink failure must fail sync_once"
    );
    assert!(
        METRICS.person_search_index_failures_total.get() > failures_before,
        "failure counter must increment"
    );
    assert_eq!(
        person_service::search_sync::load_watermark(replica_b_dir.path()),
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
    repo.delete(&person_id, &AuditContext::default())
        .await
        .expect("soft-delete person");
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
    sqlx::query("DELETE FROM persons WHERE id = $1")
        .bind(person_id)
        .execute(&db)
        .await
        .expect("cleanup test person");
}
