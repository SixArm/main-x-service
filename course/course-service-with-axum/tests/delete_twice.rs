//! SEC-B12: deleting a course that is already deleted, or never existed, is a
//! `404`. It used to answer `204` and re-stamp `deleted_at`, losing when
//! the record was really deleted, and publish another `deleted` event.
//!
//! SEC-B13: an update does not bring a deleted record back. The update
//! wrote the deletion columns from the request (or as cleared), so a plain
//! `PUT` on a deleted record answered `200` and it was served again.
//!
//! `#[ignore]`d — run with `DB_URL=… cargo test --test delete_twice -- --ignored`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

mod common;

async fn app() -> axum::Router {
    common::create_test_router().await
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(b) => {
            builder = builder.header("content-type", "application/json");
            Body::from(serde_json::to_vec(b).unwrap())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn deleted_at(id: uuid::Uuid) -> Option<chrono::DateTime<chrono::Utc>> {
    let url = std::env::var("DB_URL").expect("DB_URL");
    let db = sqlx::PgPool::connect(&url).await.unwrap();
    sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>(
        "SELECT deleted_at FROM courses WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_second_delete_is_404_and_keeps_the_first_deletion_time() {
    let app = app().await;
    let name = format!("Deletetwice {}", uuid::Uuid::new_v4().simple());
    let (status, created) = call(
        &app,
        "POST",
        "/api/courses",
        Some(&json!({ "name": name, "course_code": "DEL101", "status": "published" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id: uuid::Uuid = created["id"].as_str().unwrap().parse().unwrap();
    let uri = format!("/api/courses/{id}");

    let (status, _) = call(&app, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let first = deleted_at(id).await.expect("deleted_at is stamped");

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let (status, body) = call(&app, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(
        deleted_at(id).await,
        Some(first),
        "the deletion time is not rewritten"
    );

    let (status, _) = call(
        &app,
        "DELETE",
        &format!("/api/courses/{}", uuid::Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an unknown id");
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn an_update_does_not_bring_a_deleted_record_back() {
    let app = app().await;
    let name = format!("Staydeleted {}", uuid::Uuid::new_v4().simple());
    let (status, created) = call(
        &app,
        "POST",
        "/api/courses",
        Some(&json!({ "name": name, "course_code": "DEL101", "status": "published" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id: uuid::Uuid = created["id"].as_str().unwrap().parse().unwrap();
    let uri = format!("/api/courses/{id}");
    assert_eq!(
        call(&app, "DELETE", &uri, None).await.0,
        StatusCode::NO_CONTENT
    );
    let first = deleted_at(id).await.expect("deleted_at is stamped");

    let name = "Brought back".to_string();
    let (status, body) = call(
        &app,
        "PUT",
        &uri,
        Some(&json!({ "name": name, "course_code": "DEL101", "status": "published" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(
        call(&app, "GET", &uri, None).await.0,
        StatusCode::NOT_FOUND,
        "still deleted"
    );
    assert_eq!(
        deleted_at(id).await,
        Some(first),
        "and the deletion time is kept"
    );

    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/courses/{}", uuid::Uuid::new_v4()),
        Some(&json!({ "name": name, "course_code": "DEL101", "status": "published" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an unknown id");
}

/// `PUT` the record at `uri` back while another transaction, which holds its
/// row, is deleting it: the update's own check still sees it live, then waits
/// for the row until the delete commits.
async fn put_racing_a_delete(
    app: &axum::Router,
    uri: &str,
    delete: &'static str,
    id: uuid::Uuid,
) -> (StatusCode, Value) {
    let (status, record) = call(app, "GET", uri, None).await;
    assert_eq!(status, StatusCode::OK, "{record}");
    let url = std::env::var("DB_URL").expect("DB_URL");
    let db = sqlx::PgPool::connect(&url).await.unwrap();
    let mut deleter = db.begin().await.unwrap();
    sqlx::query(delete)
        .bind(id)
        .execute(&mut *deleter)
        .await
        .unwrap();

    let (app, uri) = (app.clone(), uri.to_string());
    let put = tokio::spawn(async move { call(&app, "PUT", &uri, Some(&record)).await });
    // Wait, up to ten seconds, until Postgres reports a backend waiting on
    // a lock.
    let mut blocked = false;
    for _ in 0..200 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        if waiting > 0 {
            blocked = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    deleter.commit().await.unwrap();
    let answer = put.await.unwrap();
    assert!(blocked, "the update never waited on the deleted row's lock");
    answer
}

/// The update filtered on the id alone after a check made before its
/// transaction, so one racing a delete brought the record back.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn an_update_racing_a_delete_does_not_bring_the_record_back() {
    let app = app().await;
    for base in ["/api/courses", "/fhir/Basic"] {
        let name = format!("{} raced", uuid::Uuid::new_v4().simple());
        let (status, created) = call(
            &app,
            "POST",
            "/api/courses",
            Some(&json!({ "name": name, "course_code": "DEL101", "status": "published" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id: uuid::Uuid = created["id"].as_str().unwrap().parse().unwrap();
        let (status, body) = put_racing_a_delete(
            &app,
            &format!("{base}/{id}"),
            "UPDATE courses SET active = false, deleted_at = now() WHERE id = $1",
            id,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{base}: {body}");
        assert!(deleted_at(id).await.is_some(), "{base}: still deleted");
        assert_eq!(
            call(&app, "GET", &format!("/api/courses/{id}"), None)
                .await
                .0,
            StatusCode::NOT_FOUND,
            "{base}: still deleted"
        );
    }
}

/// The same for an instance: its update checked before its transaction too.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn an_instance_update_racing_a_delete_does_not_bring_it_back() {
    let app = app().await;
    let (status, course) = call(
        &app,
        "POST",
        "/api/courses",
        Some(&common::course_json("raced")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{course}");
    let instances = format!("/api/courses/{}/instances", course["id"].as_str().unwrap());
    let (status, instance) = call(
        &app,
        "POST",
        &instances,
        Some(&json!({
            "id": uuid::Uuid::new_v4(),
            "course_id": course["id"],
            "name": "Autumn",
            "status": "scheduled",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{instance}");
    let id: uuid::Uuid = instance["id"].as_str().unwrap().parse().unwrap();
    let uri = format!("{instances}/{id}");
    let (status, body) = put_racing_a_delete(
        &app,
        &uri,
        "UPDATE course_instances SET deleted_at = now() WHERE id = $1",
        id,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(
        call(&app, "GET", &uri, None).await.0,
        StatusCode::NOT_FOUND,
        "still deleted"
    );
}
