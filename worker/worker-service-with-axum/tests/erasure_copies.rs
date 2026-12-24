#![warn(clippy::pedantic)]

//! What an erasure does with the copies of a record held elsewhere (UPD-4):
//! its outbox rows, its links and their audit rows, the review queue, the
//! in-memory events, and the records it was merged with.
//!
//! `#[ignore]`d: needs PostgreSQL via `DB_URL`.

mod common;

use std::sync::Arc;

use axum::extract::State;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;
use worker_service::api::rest::auth::MaybeAuthUser;
use worker_service::api::rest::handlers::erase_worker;
use worker_service::compliance::disclosure::AccessContext;
use worker_service::compliance::erasure::{self, ErasureOutcome, TOMBSTONE_NAME};
use worker_service::compliance::retention::{self, RetentionPolicy};
use worker_service::db::audit::AuditActor;
use worker_service::db::outbox::OutboxInsert;
use worker_service::db::repositories::MergeWrite;
use worker_service::db::{AuditContext, AuditLogRepository, PgWorkerRepository, WorkerRepository};
use worker_service::models::{Gender, HumanName, LinkType, Worker, WorkerLink};
use worker_service::streaming::{
    Envelope, EventKind, EventProducer, EventTransport, InMemoryEventPublisher, WorkerEvent,
};

/// A pool on `DB_URL`, migrated.
async fn connect() -> PgPool {
    let db = common::db().await;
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

fn repository(db: &PgPool) -> PgWorkerRepository {
    PgWorkerRepository::new(db.clone())
        .with_audit_log(Arc::new(AuditLogRepository::new(db.clone())))
        .with_transport(EventTransport::Outbox)
}

async fn erase(db: &PgPool, id: Uuid) -> ErasureOutcome {
    let audit = AuditLogRepository::new(db.clone());
    let mut tx = db.begin().await.unwrap();
    let outcome = erasure::erase(
        &mut tx,
        id,
        Some("tester"),
        &AccessContext::internal(),
        &audit,
    )
    .await
    .expect("erase");
    tx.commit().await.unwrap();
    outcome
}

/// Merge `duplicate` into `survivor` as the handler does, folding the link.
async fn merge(db: &PgPool, repo: &PgWorkerRepository, survivor: Uuid, duplicate: Uuid) {
    let mut tx = db.begin().await.unwrap();
    let (survivor, duplicate) = repo
        .lock_for_merge(&mut tx, &survivor, &duplicate)
        .await
        .unwrap();
    let (survivor, duplicate) = (survivor.unwrap(), duplicate.unwrap());
    let mut merged = survivor.clone();
    merged.links.push(WorkerLink {
        other_worker_id: duplicate.id,
        link_type: LinkType::Replaces,
    });
    let write = MergeWrite {
        survivor: &survivor,
        duplicate: &duplicate,
        merged: &merged,
    };
    repo.merge_on(&mut tx, write, &AuditContext::default())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// The tables of the schema holding `needle` anywhere in a row.
async fn tables_holding(db: &PgPool, needle: &str) -> Vec<String> {
    sqlx::query_scalar(
        "WITH tables AS MATERIALIZED (
             SELECT table_name::text AS name FROM information_schema.tables
             WHERE table_schema = 'public' AND table_type = 'BASE TABLE'
         )
         SELECT name FROM tables
         WHERE (xpath('/row/n/text()', query_to_xml(
                   format('SELECT count(*) AS n FROM %I t WHERE t::text LIKE %L',
                          name, '%' || $1 || '%'),
                   false, true, '')))[1]::text::bigint > 0
         ORDER BY name",
    )
    .bind(needle)
    .fetch_all(db)
    .await
    .unwrap()
}

/// Give `worker` a cross-service link with a `role`, the link's audit row and
/// event, an assessment (already soft-deleted) and its audit row, and a
/// review-queue row, each holding `secret`.
async fn spread(db: &PgPool, worker: &Worker, secret: &str) {
    let link = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO entity_links (id, from_pid, kind, to_ref, role, provenance, created_at)
         VALUES ($1, $2, 'same_identity', $3, $4, 'operator', NOW())",
    )
    .bind(link)
    .bind(worker.id)
    .bind(format!("person:{}", Uuid::new_v4()))
    .bind(secret)
    .execute(db)
    .await
    .unwrap();
    let edge = json!({ "edge_id": link, "from_ref": format!("worker:{}", worker.id),
                       "to_ref": "person:x", "role": secret });
    let audit = AuditLogRepository::new(db.clone());
    let actor = AuditActor::default();
    audit
        .log_create("worker_link", link, edge.clone(), &actor)
        .await
        .unwrap();
    let assessment = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO worker_assessments (id, worker_id, category, instrument, notes, deleted_at)
         VALUES ($1, $2, 'psychometric', 'NEO', $3, NOW())",
    )
    .bind(assessment)
    .bind(worker.id)
    .bind(secret)
    .execute(db)
    .await
    .unwrap();
    audit
        .log_delete(
            "worker_assessment",
            assessment,
            json!({ "worker_id": worker.id, "notes": secret }),
            &actor,
        )
        .await
        .unwrap();
    let event = Envelope::for_link(
        &worker.id.to_string(),
        &worker.full_name(),
        None,
        EventKind::Linked,
        edge,
    );
    let row = OutboxInsert::from_envelope(&event, OffsetDateTime::now_utc()).unwrap();
    row.insert_on(&mut db.acquire().await.unwrap())
        .await
        .unwrap();
    let mut pair = [worker.id, Uuid::new_v4()];
    pair.sort();
    sqlx::query(
        "INSERT INTO review_queue
             (id, record_id_a, record_id_b, match_score, match_quality, detection_method,
              score_breakdown, evidence, status, created_at)
         VALUES ($1, $2, $3, 0.9, 'probable', 'batch', $4, $4, 'pending', NOW())",
    )
    .bind(Uuid::new_v4())
    .bind(pair[0])
    .bind(pair[1])
    .bind(json!({ "note": secret }))
    .execute(db)
    .await
    .unwrap();
}

/// After an erasure no table holds the erased values. The published events are
/// gone; the ones still to ship keep everything but the name and the role.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_erasure_leaves_the_erased_values_in_no_table() {
    let db = connect().await;
    let repo = repository(&db);
    let ctx = AuditContext::default();
    let mut worker = repo.create(&a_worker("Everywhere"), &ctx).await.unwrap();
    let family = worker.name.family.clone();
    let secret = format!("role{}", Uuid::new_v4().simple());
    sqlx::query("UPDATE event_outbox SET published_at = NOW() WHERE entity_pid = $1")
        .bind(worker.id)
        .execute(&db)
        .await
        .unwrap();
    worker.active = false;
    repo.update(&worker, &ctx).await.unwrap();
    spread(&db, &worker, &secret).await;
    assert!(tables_holding(&db, &family).await.len() >= 3);
    assert!(tables_holding(&db, &secret).await.len() >= 5);
    let unpublished = "SELECT payload FROM event_outbox
                       WHERE entity_pid = $1 AND published_at IS NULL ORDER BY id";
    let before: Vec<Value> = sqlx::query_scalar(unpublished)
        .bind(worker.id)
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(before.len(), 2, "updated and linked");

    let outcome = erase(&db, worker.id).await;

    assert_eq!(tables_holding(&db, &family).await, Vec::<String>::new());
    assert_eq!(tables_holding(&db, &secret).await, Vec::<String>::new());
    assert_eq!(outcome.outbox_rows_cleared, 3, "{outcome:?}");
    assert_eq!(outcome.also_held_by, Vec::<String>::new());
    let mut expected = before;
    expected[0]["name"] = json!(TOMBSTONE_NAME);
    expected[1]["name"] = json!(TOMBSTONE_NAME);
    expected[1]["data"]["role"] = Value::Null;
    let after: Vec<Value> = sqlx::query_scalar(unpublished)
        .bind(worker.id)
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(after, expected);

    let context: Value =
        sqlx::query_scalar("SELECT context FROM audit_log WHERE entity_id = $1 AND action = $2")
            .bind(worker.id)
            .bind(erasure::ACTION_ERASED)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(context["outbox_rows_cleared"], 3);
    assert_eq!(context["also_held_by"], 0);
}

/// An id with no row still has its events cleared.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_erasure_of_an_unknown_id_clears_its_events() {
    let db = connect().await;
    let worker = a_worker("Unstored");
    let row = OutboxInsert::for_event(&worker, EventKind::Updated).unwrap();
    row.insert_on(&mut db.acquire().await.unwrap())
        .await
        .unwrap();

    let outcome = erase(&db, worker.id).await;

    assert!(!outcome.payload_erased);
    assert_eq!(outcome.outbox_rows_cleared, 1);
    assert_eq!(
        tables_holding(&db, &worker.name.family).await,
        Vec::<String>::new()
    );
}

/// `also_held_by` follows merges in both directions, through an erased record,
/// and past a survivor whose merge link an update dropped.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn also_held_by_names_every_record_of_the_merge_chain() {
    let db = connect().await;
    let repo = repository(&db);
    let ctx = AuditContext::default();
    let mut ids = Vec::new();
    for family in ["Chain1", "Chain2", "Chain3", "Chain4", "Outside"] {
        ids.push(repo.create(&a_worker(family), &ctx).await.unwrap().id);
    }
    let [first, second, third, last, outside] = ids[..] else {
        unreachable!()
    };
    merge(&db, &repo, third, last).await;
    merge(&db, &repo, second, third).await;
    let mut without_links = repo.get_by_id(&second).await.unwrap().unwrap();
    without_links.links.clear();
    repo.update(&without_links, &ctx).await.unwrap();
    merge(&db, &repo, first, second).await;
    let names = |mut ids: Vec<Uuid>| -> Vec<String> {
        ids.sort();
        ids.iter().map(Uuid::to_string).collect()
    };

    let outcome = erase(&db, second).await;
    assert_eq!(outcome.also_held_by, names(vec![first, third, last]));
    let held: i64 = sqlx::query_scalar(
        "SELECT (context->>'also_held_by')::bigint FROM audit_log
         WHERE entity_id = $1 AND action = $2",
    )
    .bind(second)
    .bind(erasure::ACTION_ERASED)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(held, 3);

    assert_eq!(
        erase(&db, third).await.also_held_by,
        names(vec![first, last])
    );
    assert_eq!(erase(&db, first).await.also_held_by, names(vec![last]));
    assert_eq!(erase(&db, last).await.also_held_by, Vec::<String>::new());
    assert_eq!(erase(&db, outside).await.also_held_by, Vec::<String>::new());
}

/// The retention sweep erases a merged duplicate and nothing else, and tells
/// the event publisher.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_sweep_purges_a_merged_duplicate_and_leaves_the_survivor() {
    let db = connect().await;
    let publisher = InMemoryEventPublisher::new();
    let events: Arc<dyn EventProducer> = Arc::new(publisher.clone());
    let repo = repository(&db).with_event_publisher(Arc::clone(&events));
    let ctx = AuditContext::default();
    let survivor = repo.create(&a_worker("SweptInto"), &ctx).await.unwrap();
    let duplicate = repo.create(&a_worker("Swept"), &ctx).await.unwrap();
    merge(&db, &repo, survivor.id, duplicate.id).await;
    sqlx::query("UPDATE workers SET deleted_at = NOW() - INTERVAL '400 days' WHERE id = $1")
        .bind(duplicate.id)
        .execute(&db)
        .await
        .unwrap();

    spread(&db, &duplicate, "a role").await;

    let policy = RetentionPolicy {
        deleted_days: Some(365),
        ..RetentionPolicy::default()
    };
    let report = retention::sweep(&db, None, Some(&events), &policy, false)
        .await
        .unwrap();

    assert!(report.records_purged >= 1);
    let erased: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM workers WHERE id IN ($1, $2) AND erased_at IS NOT NULL")
            .bind(survivor.id)
            .bind(duplicate.id)
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(erased, [duplicate.id]);
    let events = publisher.get_events();
    let buffered = serde_json::to_string(&events).unwrap();
    assert!(!buffered.contains(&duplicate.name.family));
    assert!(buffered.contains(&survivor.name.family));
    let about = |id: Uuid| events.iter().filter(move |e| e.worker_id() == id);
    let unlinked = |e: &&WorkerEvent| matches!(e, WorkerEvent::Unlinked { .. });
    let deleted = |e: &&WorkerEvent| matches!(e, WorkerEvent::Deleted { .. });
    assert_eq!(about(duplicate.id).filter(unlinked).count(), 1);
    // The merge had already deleted it, so the sweep did not.
    assert_eq!(about(duplicate.id).filter(deleted).count(), 0);
    assert_eq!(about(survivor.id).filter(unlinked).count(), 0);
}

/// The erase route clears the record from the buffered in-memory events, then
/// publishes what the erasure did.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn the_erase_route_clears_the_buffered_events() {
    let db = connect().await;
    let mut state = common::create_test_app_state().await;
    let publisher = InMemoryEventPublisher::new();
    state.event_publisher = Arc::new(publisher.clone());
    let worker = state
        .worker_repository
        .create(&a_worker("Buffered"), &AuditContext::default())
        .await
        .unwrap();
    publisher
        .publish(WorkerEvent::Created {
            worker: worker.clone(),
            timestamp: chrono::Utc::now(),
        })
        .unwrap();

    spread(&db, &worker, "a role").await;

    let response = erase_worker(
        State(state),
        axa::extract::Path(worker.id),
        MaybeAuthUser(None),
        AccessContext::internal(),
    )
    .await
    .into_response();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let events = publisher.get_events();
    let [
        WorkerEvent::Created { worker: held, .. },
        WorkerEvent::Unlinked { worker_id, .. },
        WorkerEvent::Deleted {
            worker_id: gone, ..
        },
    ] = &events[..]
    else {
        panic!("the event stays, then the edge and the record go: {events:?}");
    };
    assert_eq!([held.id, *worker_id, *gone], [worker.id; 3]);
    let buffered = serde_json::to_string(&events).unwrap();
    assert!(!buffered.contains(&worker.name.family), "{buffered}");
}
