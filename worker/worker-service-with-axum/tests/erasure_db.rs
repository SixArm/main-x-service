#![warn(clippy::pedantic)]

//! DB-gated tests for what a GDPR Art. 17 erasure leaves behind: no keyed
//! digest of the erased content (WK-E1), no audit row about the subject
//! left unredacted by a writer racing the erasure (WK-E2), and a record
//! that still assembles as its tombstone (WK-E3).
//!
//! A test binary of its own because the record MAC is only written when a
//! key is configured, and the key is read once per process: setting it
//! here, before anything computes a MAC, leaves every other suite's
//! process without one, as it was.

use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use sqlx::{Connection as _, PgPool};
use uuid::Uuid;
use worker_service::compliance::disclosure::AccessContext;
use worker_service::compliance::erasure;
use worker_service::compliance::record_integrity;
use worker_service::db::audit::{AuditActor, CHAIN_LOCK_KEY};
use worker_service::db::repositories::stored_record;
use worker_service::db::{AuditContext, AuditLogRepository, PgWorkerRepository, WorkerRepository};
use worker_service::models::{Gender, HumanName, Worker};

/// Configure a MAC key for this process, once, before any MAC is taken.
fn with_mac_key() {
    static KEY: Once = Once::new();
    KEY.call_once(|| {
        // Fixed rather than generated, so a rerun against the same database
        // verifies the MACs an earlier run wrote. A test key, never a
        // deployment's.
        let key = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        // SAFETY: `set_var` is `unsafe` in edition 2024 because another
        // thread may read the environment concurrently. This runs once,
        // before the first MAC is computed (the key set is read on first
        // use), and the DB suites run with one test thread.
        unsafe {
            std::env::set_var(worker_service::compliance::mac::KEY_ENV, key);
        }
    });
    assert!(
        worker_service::compliance::mac::is_enabled(),
        "the MAC key must load, or the MAC checks below check nothing"
    );
}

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

/// Hard-delete a test record, so its MAC (made with this process's key)
/// is not left for another suite to find.
async fn purge(db: &PgPool, id: Uuid) {
    for sql in [
        "DELETE FROM worker_assessments WHERE worker_id = $1",
        "DELETE FROM workers WHERE id = $1",
    ] {
        sqlx::query(sql)
            .bind(id)
            .execute(db)
            .await
            .expect("purge test record");
    }
}

/// AUD-C14: an erased record carries digests of its tombstone, which holds
/// no erased content, so it verifies and an edit to it is flagged.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_erased_record_verifies_and_an_edit_to_it_is_flagged() {
    with_mac_key();
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let created = repo
        .create(&a_worker("ErasedVerified"), &AuditContext::default())
        .await
        .unwrap();
    let before = verification_of(&db, created.id).await.1;
    erase_now(&db, created.id).await;

    let (report, after) = verification_of(&db, created.id).await;
    assert_ne!(after, before, "the digests describe the tombstone");
    assert!(report.verified, "{report:?}");
    assert_eq!(report.unhashed, 0, "{report:?}");
    assert_eq!(report.intact, 1, "{report:?}");
    assert_eq!(report.sha3_intact, 1, "{report:?}");
    assert_eq!(report.mac_valid, 1, "{report:?}");

    sqlx::query("UPDATE worker_names SET family = 'Restored' WHERE worker_id = $1")
        .bind(created.id)
        .execute(&db)
        .await
        .unwrap();
    let (report, _) = verification_of(&db, created.id).await;
    assert!(!report.verified, "an edited tombstone must be flagged");
    assert_eq!(report.mismatched.len(), 1);

    purge(&db, created.id).await;
}

/// AUD-C14: a tombstone written before erasure stamped digests is marked
/// erased by the backfill, and erasing it again stamps them.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_old_tombstone_is_marked_and_a_second_erasure_stamps_it() {
    with_mac_key();
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let created = repo
        .create(&a_worker("ErasedBefore"), &AuditContext::default())
        .await
        .unwrap();
    erase_now(&db, created.id).await;
    sqlx::query(
        "UPDATE workers SET erased_at = NULL, content_hash = NULL,
             content_hash_sha3 = NULL, content_mac = NULL
         WHERE id = $1",
    )
    .bind(created.id)
    .execute(&db)
    .await
    .unwrap();

    sqlx::query(include_str!(
        "../migrations/2026120500000007_erased_at_backfill.up.sql"
    ))
    .execute(&db)
    .await
    .expect("run the backfill");
    let marked: bool =
        sqlx::query_scalar("SELECT erased_at IS NOT NULL FROM workers WHERE id = $1")
            .bind(created.id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(marked, "the old tombstone is marked erased");

    erase_now(&db, created.id).await;
    let (report, _) = verification_of(&db, created.id).await;
    assert!(report.verified && report.intact == 1, "{report:?}");

    purge(&db, created.id).await;
}

/// Erase `id` and commit.
async fn erase_now(db: &PgPool, id: Uuid) {
    let audit = AuditLogRepository::new(db.clone());
    let access = AccessContext::from_parts(None, None, None);
    let mut txn = db.begin().await.unwrap();
    erasure::erase(&mut txn, id, Some("tester"), &access, &audit)
        .await
        .unwrap();
    txn.commit().await.unwrap();
}

/// The integrity report for the one record `id`, and its stored SHA-256.
async fn verification_of(
    db: &PgPool,
    id: Uuid,
) -> (record_integrity::RecordIntegrityReport, Option<String>) {
    let (worker, digests) = stored_record(db, id)
        .await
        .expect("the record reads")
        .expect("the row is retained");
    let sha256 = digests.content_hash.clone();
    let report = record_integrity::verify(&[record_integrity::StoredRecord {
        worker,
        sha256: digests.content_hash,
        sha3: digests.content_hash_sha3,
        mac: digests.content_mac,
        deleted_at_micros: digests.deleted_at.map(|d| d.timestamp_micros()),
    }]);
    (report, sha256)
}

/// Whether backend `pid` is waiting for an advisory lock.
async fn waits_on_advisory_lock(db: &PgPool, pid: i32) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_locks
                        WHERE pid = $1 AND locktype = 'advisory' AND NOT granted)",
    )
    .bind(pid)
    .fetch_one(db)
    .await
    .expect("read pg_locks")
}

/// WK-E2: an audit row about the subject that is appended while the
/// erasure runs is redacted with the rest.
///
/// A second session holds the chain lock, so the erasure blocks on it.
/// Once `pg_locks` shows it waiting, that session appends a chained row
/// about the subject, commits it, and releases the lock. Taking the lock
/// before the redaction sweep means the sweep runs after that row
/// committed, and redacts it. Taking it after (in the `erased` append)
/// means the sweep has already run, and the row survives unredacted.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn erasure_redacts_an_audit_row_appended_while_it_waits() {
    with_mac_key();
    let db = connect().await;
    let audit = Arc::new(AuditLogRepository::new(db.clone()));
    let repo = PgWorkerRepository::new(db.clone()).with_audit_log(Arc::clone(&audit));
    let created = repo
        .create(&a_worker("ErasedLate"), &AuditContext::default())
        .await
        .unwrap();
    let id = created.id;

    // The holder takes the chain lock at session level.
    let mut holder = db.acquire().await.unwrap();
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(CHAIN_LOCK_KEY)
        .execute(&mut *holder)
        .await
        .unwrap();

    // The erasure, on a connection of its own, in its own transaction.
    let mut eraser = db.acquire().await.unwrap();
    let eraser_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *eraser)
        .await
        .unwrap();
    let erase_audit = Arc::clone(&audit);
    let erasing = tokio::spawn(async move {
        let access = AccessContext::from_parts(None, None, None);
        let mut txn = eraser.begin().await.unwrap();
        let outcome = erasure::erase(&mut txn, id, Some("tester"), &access, &erase_audit)
            .await
            .unwrap();
        txn.commit().await.unwrap();
        outcome
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    while !waits_on_advisory_lock(&db, eraser_pid).await {
        assert!(
            Instant::now() < deadline,
            "the erasure never waited on the chain lock"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Append a chained row about the subject while the erasure waits.
    // The holder's session lock makes the append's own lock re-entrant.
    audit
        .log_access_on(
            &mut *holder,
            "Worker",
            id,
            "READ",
            &AuditActor::default(),
            &AccessContext::from_parts(Some("care"), None, None),
        )
        .await
        .unwrap();
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(CHAIN_LOCK_KEY)
        .execute(&mut *holder)
        .await
        .unwrap();
    drop(holder);

    let outcome = tokio::time::timeout(Duration::from_secs(20), erasing)
        .await
        .expect("the erasure finishes once the lock is free")
        .unwrap();
    assert!(outcome.audit_rows_redacted >= 2, "{outcome:?}");

    let unredacted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log
         WHERE entity_id = $1 AND action <> $2 AND redacted_at IS NULL",
    )
    .bind(id)
    .bind(erasure::ACTION_ERASED)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        unredacted, 0,
        "an audit row about the subject survived the erasure unredacted"
    );

    let report = audit.verify_chain(1000).await.unwrap();
    assert!(report.verified, "the chain must still verify: {report:?}");

    purge(&db, id).await;
}

/// WK-E3: an erased record still assembles. Its tombstone name is the
/// primary name, so a read of the deleted row through the repository
/// returns the tombstone rather than failing with "Worker has no primary
/// name". The erased content stays gone and the digests stay NULL (WK-E1).
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_erased_record_reassembles_as_its_tombstone() {
    with_mac_key();
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let mut worker = a_worker("ErasedReassembled");
    worker.tax_id = Some("123-45-6789".to_string());
    worker.additional_names.push(HumanName {
        use_type: None,
        family: "AliasToErase".to_string(),
        given: vec!["Alias".to_string()],
        prefix: vec![],
        suffix: vec![],
    });
    let created = repo
        .create(&worker, &AuditContext::default())
        .await
        .unwrap();

    let audit = AuditLogRepository::new(db.clone());
    let access = AccessContext::from_parts(None, None, None);
    let mut txn = db.begin().await.unwrap();
    erasure::erase(&mut txn, created.id, Some("tester"), &access, &audit)
        .await
        .unwrap();
    txn.commit().await.unwrap();

    let (stored, digests) = stored_record(&db, created.id)
        .await
        .expect("an erased record must assemble through the repository")
        .expect("the erased row is retained");
    assert_eq!(stored.name.family, erasure::TOMBSTONE_NAME);
    assert!(stored.name.given.is_empty(), "no given name survives");
    assert!(
        stored.additional_names.is_empty(),
        "no alias survives erasure: {:?}",
        stored.additional_names
    );
    assert_eq!(stored.tax_id, None, "the tax id is scrubbed");
    assert_eq!(stored.birth_date, None, "the birth date is scrubbed");
    assert_eq!(stored.gender, Gender::Unknown);
    assert!(digests.deleted_at.is_some(), "the erased record is retired");
    assert!(digests.content_hash.is_some(), "the tombstone is hashed");
    assert!(digests.content_mac.is_some(), "the tombstone carries a MAC");

    purge(&db, created.id).await;
}

/// WK-E3: the backfill migration flags a tombstone an earlier erasure
/// wrote non-primary, so that record assembles too. The earlier erasure
/// is simulated by un-flagging a fresh tombstone; the migration's SQL is
/// then run again (it is idempotent and narrow).
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn the_backfill_flags_an_old_non_primary_tombstone() {
    with_mac_key();
    let db = connect().await;
    let repo = PgWorkerRepository::new(db.clone());
    let created = repo
        .create(&a_worker("ErasedBackfill"), &AuditContext::default())
        .await
        .unwrap();
    let audit = AuditLogRepository::new(db.clone());
    let access = AccessContext::from_parts(None, None, None);
    let mut txn = db.begin().await.unwrap();
    erasure::erase(&mut txn, created.id, Some("tester"), &access, &audit)
        .await
        .unwrap();
    txn.commit().await.unwrap();

    // An erasure of that time also left the record unhashed.
    sqlx::query(
        "UPDATE workers SET content_hash = NULL, content_hash_sha3 = NULL,
             content_mac = NULL
         WHERE id = $1",
    )
    .bind(created.id)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE worker_names SET is_primary = FALSE WHERE worker_id = $1")
        .bind(created.id)
        .execute(&db)
        .await
        .unwrap();
    assert!(
        stored_record(&db, created.id).await.is_err(),
        "the simulated pre-fix tombstone must fail to assemble, or this tests nothing"
    );

    // One statement, so it runs as one prepared query.
    sqlx::query(include_str!(
        "../migrations/2026110800000002_erased_tombstone_name_primary.up.sql"
    ))
    .execute(&db)
    .await
    .expect("run the backfill");

    let (stored, digests) = stored_record(&db, created.id)
        .await
        .expect("the backfilled tombstone assembles")
        .expect("the erased row is retained");
    assert_eq!(stored.name.family, erasure::TOMBSTONE_NAME);
    assert_eq!(digests.content_hash, None, "the backfill rehashes nothing");
    assert_eq!(digests.content_mac, None);

    purge(&db, created.id).await;
}
