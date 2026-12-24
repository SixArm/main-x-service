//! DB-gated tests for erasure and retention against concurrent writers
//! (`tasks.md` AUD-C2). Each holds one transaction open, waits until
//! PostgreSQL reports the other blocked behind it, then commits.

use std::time::{Duration, Instant};

use sqlx::PgPool;
use uuid::Uuid;
use worker_service::compliance::disclosure::AccessContext;
use worker_service::compliance::erasure;
use worker_service::compliance::retention::{self, RetentionPolicy};
use worker_service::db::{AuditContext, AuditLogRepository, PgWorkerRepository, WorkerRepository};
use worker_service::models::{Gender, HumanName, Worker};
use worker_service::search::SearchEngine;

/// A pool on `DB_URL`, migrated.
async fn connect() -> PgPool {
    let url = std::env::var("DB_URL").expect("DB_URL must be set for DB tests");
    let db = PgPool::connect(&url).await.expect("connect to DB_URL");
    worker_service::db::MIGRATOR
        .run(&db)
        .await
        .expect("run migrations");
    db
}

fn a_worker(family: &str) -> Worker {
    Worker::new(
        HumanName {
            use_type: None,
            family: format!("{family}{}", Uuid::new_v4().simple()),
            given: vec!["Test".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    )
}

/// Wait until some backend of this database is blocked on a lock.
async fn wait_for_a_blocked_backend(db: &PgPool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let blocked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(db)
        .await
        .expect("read pg_stat_activity");
        if blocked > 0 {
            return;
        }
        assert!(Instant::now() < deadline, "the second writer never blocked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Family names stored for `id` that are not the erasure tombstone.
async fn surviving_names(db: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar("SELECT family FROM worker_names WHERE worker_id = $1 AND family <> $2")
        .bind(id)
        .bind(erasure::TOMBSTONE_NAME)
        .fetch_all(db)
        .await
        .expect("read names")
}

async fn erase(db: PgPool, id: Uuid) {
    let audit = AuditLogRepository::new(db.clone());
    let mut tx = db.begin().await.expect("begin");
    erasure::erase(
        &mut tx,
        id,
        Some("tester"),
        &AccessContext::internal(),
        &audit,
    )
    .await
    .expect("erase");
    tx.commit().await.expect("commit");
}

/// A record that stops qualifying after it was selected, but before it was
/// erased, is left alone.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_sweep_leaves_a_record_that_requalified_after_selection() {
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let created = repo
        .create(&a_worker("Requalified"), &AuditContext::default())
        .await
        .unwrap();
    // An insert-time stamp is the only way past the `updated_at` trigger.
    sqlx::query("ALTER TABLE workers DISABLE TRIGGER USER")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workers SET active = FALSE, updated_at = NOW() - INTERVAL '400 days'
         WHERE id = $1",
    )
    .bind(created.id)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE workers ENABLE TRIGGER USER")
        .execute(&db)
        .await
        .unwrap();

    let mut reactivation = db.begin().await.unwrap();
    sqlx::query("UPDATE workers SET active = TRUE WHERE id = $1")
        .bind(created.id)
        .execute(&mut *reactivation)
        .await
        .unwrap();

    let policy = RetentionPolicy {
        inactive_days: Some(365),
        ..RetentionPolicy::default()
    };
    let sweeping = tokio::spawn({
        let db = db.clone();
        async move { retention::sweep(&db, None, None, &policy, false).await }
    });
    wait_for_a_blocked_backend(&db).await;
    reactivation.commit().await.unwrap();
    let report = sweeping.await.unwrap().unwrap();

    assert_eq!(
        surviving_names(&db, created.id).await,
        [created.name.family]
    );
    assert_eq!(report.records_purged, 0, "nothing was really erased");
}

/// A sweep removes what it purges from the search index.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_sweep_removes_the_purged_record_from_the_search_index() {
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let ctx = AuditContext::default();
    let created = repo.create(&a_worker("Indexed"), &ctx).await.unwrap();
    repo.delete(&created.id, &ctx).await.unwrap();
    sqlx::query("UPDATE workers SET deleted_at = NOW() - INTERVAL '400 days' WHERE id = $1")
        .bind(created.id)
        .execute(&db)
        .await
        .unwrap();
    let index = tempfile::TempDir::new().unwrap();
    let search = std::sync::Arc::new(SearchEngine::new(index.path()).unwrap());
    search.index_worker(&created).unwrap();
    search.reload().unwrap();
    assert_eq!(search.search(&created.name.family, 10).unwrap().len(), 1);

    let policy = RetentionPolicy {
        deleted_days: Some(365),
        ..RetentionPolicy::default()
    };
    let report = retention::sweep(&db, Some(&search), None, &policy, false)
        .await
        .unwrap();

    search.reload().unwrap();
    assert!(search.search(&created.name.family, 10).unwrap().is_empty());
    assert!(report.records_purged >= 1);
    assert_eq!(report.search_removals_failed, 0);
}

/// An erasure that arrives while an update is in flight waits for it, so the
/// rows that update inserts are erased too. The update is made by hand, in
/// the order the repository makes it: the parent row, then the child rows.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_erasure_removes_what_an_in_flight_update_wrote() {
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let worker = repo
        .create(&a_worker("InFlight"), &AuditContext::default())
        .await
        .unwrap();

    let mut update = db.begin().await.unwrap();
    sqlx::query("UPDATE workers SET updated_at = NOW() WHERE id = $1")
        .bind(worker.id)
        .execute(&mut *update)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO worker_names (id, worker_id, family, given, prefix, suffix, is_primary)
         VALUES ($1, $2, 'Pending', ARRAY[]::text[], ARRAY[]::text[], ARRAY[]::text[], FALSE)",
    )
    .bind(Uuid::new_v4())
    .bind(worker.id)
    .execute(&mut *update)
    .await
    .unwrap();
    let erasing = tokio::spawn(erase(db.clone(), worker.id));
    wait_for_a_blocked_backend(&db).await;
    update.commit().await.unwrap();
    erasing.await.unwrap();

    assert_eq!(surviving_names(&db, worker.id).await, Vec::<String>::new());
}

/// Neither an update nor a merge writes personal data back onto a tombstone.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_erased_record_takes_no_update_and_survives_no_merge() {
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let ctx = AuditContext::default();
    let survivor = repo.create(&a_worker("Tombstoned"), &ctx).await.unwrap();
    let duplicate = repo.create(&a_worker("Duplicate"), &ctx).await.unwrap();
    erase(db.clone(), survivor.id).await;

    assert!(repo.update(&survivor, &ctx).await.is_err());
    let mut merge = db.begin().await.unwrap();
    let (found, _) = repo
        .lock_for_merge(&mut merge, &survivor.id, &duplicate.id)
        .await
        .unwrap();
    assert!(found.is_none(), "a tombstone is no survivor");
    drop(merge);

    assert_eq!(
        surviving_names(&db, survivor.id).await,
        Vec::<String>::new()
    );
    assert!(
        repo.get_by_id(&duplicate.id).await.unwrap().is_some(),
        "a refused merge deletes nothing"
    );
}
