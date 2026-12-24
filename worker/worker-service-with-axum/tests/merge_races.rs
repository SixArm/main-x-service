#![warn(clippy::pedantic)]

//! A merge, a delete, an update or a link write against a concurrent writer
//! (UPD-3, UPD-4). Each test holds
//! one transaction open, waits until PostgreSQL reports the request blocked
//! behind it, then commits.
//!
//! `#[ignore]`d: needs PostgreSQL via `DB_URL`.

mod common;

use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;
use worker_service::api::rest::AppState;
use worker_service::compliance::disclosure::AccessContext;
use worker_service::compliance::erasure;
use worker_service::db::AuditContext;
use worker_service::db::repositories::MergeWrite;
use worker_service::models::{Gender, HumanName, Worker};

async fn call(app: axum::Router, method: &str, uri: String, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Wait until some backend of this database is blocked on a row lock.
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
        assert!(Instant::now() < deadline, "the request never blocked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Store a worker directly, past the create-time duplicate check.
async fn seed(state: &AppState, family: &str) -> Worker {
    let record = Worker::new(
        HumanName {
            use_type: None,
            family: format!("{family}{}", Uuid::new_v4().simple()),
            given: vec!["Test".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    );
    state
        .worker_repository
        .create(&record, &AuditContext::default())
        .await
        .expect("seed a worker")
}

/// Edits of both records that commit while the merge waits for its locks are
/// in the merged survivor, and in the audit rows of the merge.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_edit_committed_while_a_merge_waits_is_kept() {
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let main = seed(&state, "RaceMain").await;
    let duplicate = seed(&state, "RaceDuplicate").await;
    let tax_id = Uuid::new_v4().simple().to_string();

    let mut edit = state.db.begin().await.unwrap();
    sqlx::query(
        "UPDATE workers SET tax_id = CASE WHEN id = $1 THEN $2 ELSE tax_id END
         WHERE id IN ($1, $3)",
    )
    .bind(main.id)
    .bind(&tax_id)
    .bind(duplicate.id)
    .execute(&mut *edit)
    .await
    .unwrap();
    sqlx::query("UPDATE worker_names SET given = ARRAY['Edited'] WHERE worker_id = $1")
        .bind(duplicate.id)
        .execute(&mut *edit)
        .await
        .unwrap();
    let merging = tokio::spawn(call(
        app.clone(),
        "POST",
        "/api/workers/merge".to_string(),
        json!({ "main_worker_id": main.id, "duplicate_worker_id": duplicate.id }),
    ));
    wait_for_a_blocked_backend(&state.db).await;
    edit.commit().await.unwrap();
    let (status, body) = merging.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");

    let stored = state
        .worker_repository
        .get_by_id(&main.id)
        .await
        .unwrap()
        .expect("the survivor is live");
    assert_eq!(stored.tax_id, Some(tax_id.clone()), "the main's edit");
    assert!(
        stored
            .additional_names
            .iter()
            .any(|n| n.given == ["Edited".to_string()]),
        "the duplicate's edit: {:?}",
        stored.additional_names
    );

    let update = state
        .audit_log
        .rows_for(None, main.id, Some("UPDATE"))
        .await
        .unwrap();
    assert_eq!(update.len(), 1, "the merge's audit row");
    assert_eq!(
        update[0].old_values.as_ref().unwrap()["tax_id"],
        tax_id.as_str(),
        "the merge's audit row starts from what it merged"
    );
}

/// The audit rows of a merge belong to its transaction: a merge that rolls
/// back leaves none, and until it commits nobody else sees any.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_merge_that_rolls_back_leaves_no_audit_row() {
    let state = common::create_test_app_state().await;
    let main = seed(&state, "RollbackMain").await;
    let duplicate = seed(&state, "RollbackDuplicate").await;
    let rows = "SELECT count(*) FROM audit_log
                WHERE entity_id IN ($1, $2) AND action IN ('UPDATE', 'DELETE')";

    let mut txn = state.db.begin().await.unwrap();
    let (survivor, folded) = state
        .worker_repository
        .lock_for_merge(&mut txn, &main.id, &duplicate.id)
        .await
        .unwrap();
    let (survivor, folded) = (survivor.unwrap(), folded.unwrap());
    let write = MergeWrite {
        survivor: &survivor,
        duplicate: &folded,
        merged: &survivor,
    };
    state
        .worker_repository
        .merge_on(&mut txn, write, &AuditContext::default())
        .await
        .unwrap();
    let inside: i64 = sqlx::query_scalar(rows)
        .bind(main.id)
        .bind(duplicate.id)
        .fetch_one(&mut *txn)
        .await
        .unwrap();
    assert_eq!(inside, 2, "one row for each record");
    txn.rollback().await.unwrap();

    let after: i64 = sqlx::query_scalar(rows)
        .bind(main.id)
        .bind(duplicate.id)
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(after, 0, "the merge never happened");
}

/// A merge that waits for the duplicate's deletion finds it gone: nothing of
/// it is folded into the survivor.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_merge_waiting_for_a_delete_of_the_duplicate_is_not_found() {
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let main = seed(&state, "GoneMain").await;
    let duplicate = seed(&state, "GoneDuplicate").await;

    let mut deletion = state.db.begin().await.unwrap();
    sqlx::query("UPDATE workers SET deleted_at = NOW() WHERE id = $1")
        .bind(duplicate.id)
        .execute(&mut *deletion)
        .await
        .unwrap();
    let merging = tokio::spawn(call(
        app.clone(),
        "POST",
        "/api/workers/merge".to_string(),
        json!({ "main_worker_id": main.id, "duplicate_worker_id": duplicate.id }),
    ));
    wait_for_a_blocked_backend(&state.db).await;
    deletion.commit().await.unwrap();
    let (status, body) = merging.await.unwrap();
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let stored = state.worker_repository.get_by_id(&main.id).await.unwrap();
    assert!(stored.unwrap().additional_names.is_empty());
}

/// A delete that waits for an erasure is a `404` on both surfaces, and leaves
/// the tombstone as the erasure wrote it.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_delete_waiting_for_an_erasure_changes_nothing() {
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    for route in ["/api/workers", "/fhir/Practitioner"] {
        let worker = seed(&state, "DeleteRace").await;
        let mut erasing = state.db.begin().await.unwrap();
        erasure::erase(
            &mut erasing,
            worker.id,
            Some("the-eraser"),
            &AccessContext::internal(),
            &state.audit_log,
        )
        .await
        .unwrap();
        let deleting = tokio::spawn(call(
            app.clone(),
            "DELETE",
            format!("{route}/{}", worker.id),
            Value::Null,
        ));
        wait_for_a_blocked_backend(&state.db).await;
        erasing.commit().await.unwrap();
        let (status, body) = deleting.await.unwrap();
        assert_eq!(status, StatusCode::NOT_FOUND, "{route}: {body}");

        let deleted_by: Option<String> =
            sqlx::query_scalar("SELECT deleted_by FROM workers WHERE id = $1")
                .bind(worker.id)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(deleted_by.as_deref(), Some("the-eraser"), "{route}");
        let deletions = state
            .audit_log
            .rows_for(None, worker.id, Some("DELETE"))
            .await
            .unwrap();
        assert!(deletions.is_empty(), "{route}: a delete that did nothing");
    }
}

/// How a record is removed while a request waits for its row.
#[derive(Debug, Clone, Copy)]
enum Removal {
    Deletion,
    Erasure,
}

/// Remove the worker `id` in a transaction left open, so that a request about
/// it has to wait.
async fn begin_removal(
    state: &AppState,
    id: Uuid,
    removal: Removal,
) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = state.db.begin().await.unwrap();
    match removal {
        Removal::Deletion => {
            sqlx::query("UPDATE workers SET deleted_at = NOW() WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        Removal::Erasure => {
            let ctx = AccessContext::internal();
            erasure::erase(&mut tx, id, None, &ctx, &state.audit_log)
                .await
                .unwrap();
        }
    }
    tx
}

/// An update that waits for a deletion or an erasure is a `404` on both
/// surfaces, not a `500`, and writes nothing.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_update_waiting_for_a_removal_is_not_found() {
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    for route in ["/api/workers", "/fhir/Practitioner"] {
        for removal in [Removal::Deletion, Removal::Erasure] {
            let worker = seed(&state, "UpdateRace").await;
            let uri = format!("{route}/{}", worker.id);
            let (status, body) = call(app.clone(), "GET", uri.clone(), Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let body = body.get("data").cloned().unwrap_or(body);

            let removing = begin_removal(&state, worker.id, removal).await;
            let updating = tokio::spawn(call(app.clone(), "PUT", uri, body));
            wait_for_a_blocked_backend(&state.db).await;
            removing.commit().await.unwrap();
            let (status, body) = updating.await.unwrap();
            assert_eq!(status, StatusCode::NOT_FOUND, "{route} {removal:?}: {body}");
            let updates = state
                .audit_log
                .rows_for(None, worker.id, Some("UPDATE"))
                .await
                .unwrap();
            assert!(updates.is_empty(), "{route} {removal:?}");
        }
    }
}

/// Create an edge from `id` through the API and return its id.
async fn link(app: &axum::Router, id: Uuid) -> Uuid {
    let (status, body) = call(
        app.clone(),
        "POST",
        format!("/api/workers/{id}/links"),
        an_edge(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let edge = body.get("data").unwrap_or(&body);
    edge["id"].as_str().unwrap().parse().unwrap()
}

fn an_edge() -> Value {
    json!({ "kind": "same_identity", "to_ref": format!("person:{}", Uuid::new_v4()) })
}

/// A link created while its worker is being removed is a `404`: no edge and
/// no audit row is written for the worker just removed.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_link_waiting_for_a_removal_is_not_written() {
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    for removal in [Removal::Deletion, Removal::Erasure] {
        let worker = seed(&state, "LinkRace").await;
        let removing = begin_removal(&state, worker.id, removal).await;
        let linking = tokio::spawn(call(
            app.clone(),
            "POST",
            format!("/api/workers/{}/links", worker.id),
            an_edge(),
        ));
        wait_for_a_blocked_backend(&state.db).await;
        removing.commit().await.unwrap();
        let (status, body) = linking.await.unwrap();
        assert_eq!(status, StatusCode::NOT_FOUND, "{removal:?}: {body}");

        let edges: i64 =
            sqlx::query_scalar("SELECT count(*) FROM entity_links WHERE from_pid = $1")
                .bind(worker.id)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(edges, 0, "{removal:?}");
    }
}

/// A withdrawal that waits for the removal of its worker, or for another
/// withdrawal of the same edge, is a `404` and writes no audit row.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_withdrawal_of_an_edge_already_gone_is_not_found() {
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    for removal in [Some(Removal::Erasure), Some(Removal::Deletion), None] {
        let worker = seed(&state, "WithdrawRace").await;
        let edge = link(&app, worker.id).await;
        let first = if let Some(removal) = removal {
            begin_removal(&state, worker.id, removal).await
        } else {
            let mut tx = state.db.begin().await.unwrap();
            sqlx::query("UPDATE entity_links SET deleted_at = NOW() WHERE id = $1")
                .bind(edge)
                .execute(&mut *tx)
                .await
                .unwrap();
            tx
        };
        let withdrawing = tokio::spawn(call(
            app.clone(),
            "DELETE",
            format!("/api/workers/{}/links/{edge}", worker.id),
            Value::Null,
        ));
        wait_for_a_blocked_backend(&state.db).await;
        first.commit().await.unwrap();
        let (status, body) = withdrawing.await.unwrap();
        assert_eq!(status, StatusCode::NOT_FOUND, "{removal:?}: {body}");
        let withdrawals = state
            .audit_log
            .rows_for(None, edge, Some("DELETE"))
            .await
            .unwrap();
        assert!(withdrawals.is_empty(), "{removal:?}");
    }
}

/// The audit row commits with the write it records, so an erasure cannot run
/// between the two and leave the row's snapshot behind: while the audit row
/// waits for the chain, nobody else sees the write.
#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_write_is_not_visible_before_its_audit_row() {
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let mut worker = seed(&state, "AuditedWrite").await;
    let edge = link(&app, worker.id).await;
    let mut created = worker.clone();
    created.id = Uuid::new_v4();
    worker.name.given = vec!["Renamed".to_string()];
    let uri = format!("/api/workers/{}", worker.id);
    let links = format!("{uri}/links");
    let writes = [
        ("create", None),
        ("update", Some(("PUT", uri.clone(), json!(worker)))),
        ("link", Some(("POST", links.clone(), an_edge()))),
        (
            "unlink",
            Some(("DELETE", format!("{links}/{edge}"), Value::Null)),
        ),
        ("delete", Some(("DELETE", uri, Value::Null))),
    ];
    for (name, request) in writes {
        let before = visible(&state, &[worker.id, created.id]).await;
        let mut chain = state.db.begin().await.unwrap();
        worker_service::db::audit::lock_chain(&mut chain)
            .await
            .unwrap();
        let writing = match request {
            None => {
                let (repo, record) = (state.worker_repository.clone(), created.clone());
                tokio::spawn(async move {
                    repo.create(&record, &AuditContext::default())
                        .await
                        .expect("create");
                    (StatusCode::CREATED, Value::Null)
                })
            }
            Some((method, uri, body)) => tokio::spawn(call(app.clone(), method, uri, body)),
        };
        wait_for_a_blocked_backend(&state.db).await;
        let during = visible(&state, &[worker.id, created.id]).await;
        chain.commit().await.unwrap();
        let (status, body) = writing.await.unwrap();
        assert!(status.is_success(), "{name}: {status} {body}");
        assert_eq!(during, before, "{name} was visible before its audit row");
        assert_ne!(
            visible(&state, &[worker.id, created.id]).await,
            before,
            "{name} wrote something"
        );
    }
}

/// The live workers among `ids` with their live edges, as another reader sees
/// them.
async fn visible(state: &AppState, ids: &[Uuid]) -> Vec<Value> {
    let mut found = Vec::new();
    for id in ids {
        let record = state.worker_repository.get_by_id(id).await.unwrap();
        let edges: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM entity_links WHERE from_pid = $1 AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_one(&state.db)
        .await
        .unwrap();
        found.push(json!([record, edges]));
    }
    found
}
