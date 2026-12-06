//! DB-gated tests for assessment writes that overlap (`tasks.md` AUD-C3,
//! AUD-C7): an edit, a withdrawal and a key rotation must not undo one
//! another.

mod common;

use std::time::{Duration, Instant};

use axum::{body::Body, http::Request, http::StatusCode};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;
use worker_service::compliance::data_encryption::CipherKeySet;
use worker_service::db::assessments::{self, AssessmentUpdate};
use worker_service::db::models::worker_assessments as row;
use worker_service::db::{AuditContext, PgWorkerRepository, WorkerRepository};
use worker_service::models::assessment::{
    Assessment, AssessmentCategory, AssessmentResult, AssessmentScale, AssessmentStatus,
};
use worker_service::models::{Gender, HumanName, Worker};
use worker_service::tasks::assessment_reencrypt::run_pass;

/// A worker with one completed assessment.
async fn seed(db: &PgPool) -> row::Model {
    let worker = Worker::new(
        HumanName {
            use_type: None,
            family: format!("Assessed{}", Uuid::new_v4().simple()),
            given: vec!["Test".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    );
    let worker = PgWorkerRepository::new(db.clone())
        .create(&worker, &AuditContext::default())
        .await
        .unwrap();
    let mut a = Assessment::new(worker.id, AssessmentCategory::Aptitude, "Numerical");
    a.status = AssessmentStatus::Completed;
    a.administered_on = chrono::NaiveDate::from_ymd_opt(2026, 1, 10);
    a.notes = Some("note".to_string());
    a.results.push(AssessmentResult::percentile(
        AssessmentScale::LogicalThinking,
        75.0,
    ));
    assessments::insert(db, &a).await.unwrap()
}

fn rename(to: &str) -> AssessmentUpdate {
    AssessmentUpdate {
        instrument: Some(to.to_string()),
        ..AssessmentUpdate::default()
    }
}

async fn stored(db: &PgPool, id: Uuid) -> (String, bool) {
    sqlx::query_as(
        "SELECT instrument, deleted_at IS NOT NULL FROM worker_assessments WHERE id = $1",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .unwrap()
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
        .unwrap();
        if blocked > 0 {
            return;
        }
        assert!(Instant::now() < deadline, "the second writer never blocked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A write made from a copy read before a withdrawal does not undo it.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_stale_write_cannot_undo_a_withdrawal() {
    let db = common::db().await;
    let read_before = seed(&db).await;
    assessments::soft_delete(&db, read_before.clone())
        .await
        .unwrap();

    assert!(
        assessments::update(&db, read_before.clone(), &rename("Stale"))
            .await
            .is_err()
    );
    assert_eq!(
        stored(&db, read_before.id).await,
        ("Numerical".into(), true)
    );
}

/// An edit that arrives while a withdrawal is committing finds nothing.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_edit_that_overlaps_a_withdrawal_is_refused() {
    let app = common::create_test_router().await;
    let db = common::db().await;
    let seeded = seed(&db).await;

    let mut withdrawal = db.begin().await.unwrap();
    sqlx::query("UPDATE worker_assessments SET deleted_at = NOW() WHERE id = $1")
        .bind(seeded.id)
        .execute(&mut *withdrawal)
        .await
        .unwrap();
    let request = Request::builder()
        .method("PUT")
        .uri(format!(
            "/api/workers/{}/assessments/{}",
            seeded.worker_id, seeded.id
        ))
        .header("content-type", "application/json")
        .body(Body::from(r#"{"instrument":"Overlapping"}"#))
        .unwrap();
    let editing = tokio::spawn(app.oneshot(request));
    wait_for_a_blocked_backend(&db).await;
    withdrawal.commit().await.unwrap();

    let response = editing.await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(stored(&db, seeded.id).await, ("Numerical".into(), true));
}

const K1: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const K2: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

fn keys(id: &str, root: &str) -> CipherKeySet {
    CipherKeySet::load("worker-service", Some(root), None, Some(id))
}

/// Rows encrypted with a key only this binary holds would fail every other
/// suite that reads them.
async fn purge_encrypted(db: &PgPool) {
    sqlx::query("DELETE FROM worker_assessments WHERE results ? '_enc'")
        .execute(db)
        .await
        .unwrap();
}

/// Rotation rewrites the row it locked, not the one it read earlier.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn rotation_keeps_an_edit_made_while_it_waits() {
    let db = common::db().await;
    let seeded = seed(&db).await;

    let mut edit = db.begin().await.unwrap();
    assessments::update(&mut *edit, seeded.clone(), &rename("Edited"))
        .await
        .unwrap();
    let rotating = tokio::spawn({
        let db = db.clone();
        async move { assessments::reencrypt_row(&db, seeded.id, &keys("k1", K1)).await }
    });
    wait_for_a_blocked_backend(&db).await;
    edit.commit().await.unwrap();
    assert!(rotating.await.unwrap().unwrap(), "the row was encrypted");

    assert_eq!(stored(&db, seeded.id).await.0, "Edited");
    purge_encrypted(&db).await;
}

/// AUD-C7: a pass walks every batch, and says which keys are still needed.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_pass_covers_every_batch_and_reports_the_keys_still_needed() {
    let db = common::db().await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(seed(&db).await.id);
    }
    assessments::soft_delete(
        &db,
        assessments::rows_after(&db, None, 1_000)
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.id == ids[0])
            .unwrap(),
    )
    .await
    .unwrap();

    let before = run_pass(&db, &keys("k1", K1), false, 2).await.unwrap();
    assert!(before.remaining["plaintext"] >= 5);
    assert_eq!(before.reencrypted, 0);
    assert!(!before.is_complete());

    let applied = run_pass(&db, &keys("k1", K1), true, 2).await.unwrap();
    assert!(applied.reencrypted >= 5, "{applied:?}");
    assert!(applied.is_complete(), "{applied:?}");

    // Without k1 loaded nothing can be moved, and the report names it.
    let without_k1 = run_pass(&db, &keys("k2", K2), true, 2).await.unwrap();
    assert!(without_k1.remaining["k1"] >= 5, "{without_k1:?}");
    assert!(without_k1.unreadable >= 5);
    assert!(!without_k1.is_complete());

    purge_encrypted(&db).await;
}
