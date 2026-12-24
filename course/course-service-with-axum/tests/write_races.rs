//! Merges and deletes that race another write (repo `tasks.md` UPD-3).
//!
//! A merge read both records before it locked them, so an edit committed in
//! between was overwritten. A soft delete that waited on another delete
//! stamped the row a second time. The merge-history row was written after the
//! merge had committed. The instance races follow from a merge moving
//! instances (UPD-5): none may be left behind, or go back.
//!
//! `#[ignore]`d — run with `DB_URL=… cargo test --test write_races -- --ignored`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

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

async fn db() -> sqlx::PgPool {
    let url = std::env::var("DB_URL").expect("DB_URL");
    sqlx::PgPool::connect(&url).await.unwrap()
}

/// Send the request while another transaction has made `edits` and not yet
/// committed them, wait until Postgres reports the request waiting on a row
/// lock, commit, and return the answer.
async fn call_while_editing(
    app: &axum::Router,
    edits: &[(&'static str, Uuid)],
    (method, uri, body): (&'static str, &str, Option<Value>),
) -> (StatusCode, Value) {
    let db = db().await;
    let mut editor = db.begin().await.unwrap();
    for (sql, id) in edits {
        let done = sqlx::query(*sql)
            .bind(id)
            .execute(&mut *editor)
            .await
            .unwrap();
        assert_eq!(done.rows_affected(), 1, "{sql}");
    }

    let (app, uri) = (app.clone(), uri.to_string());
    let request = tokio::spawn(async move { call(&app, method, &uri, body.as_ref()).await });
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
    editor.commit().await.unwrap();
    let answer = request.await.unwrap();
    assert!(
        blocked,
        "the request never waited on the row lock: {answer:?}"
    );
    answer
}

async fn create(app: &axum::Router, label: &str) -> Uuid {
    // Two random names can score as duplicates, which is a `409`.
    for _ in 0..20 {
        let name = format!("{} {label}", Uuid::new_v4().simple());
        let body = json!({ "name": name });
        let (status, created) = call(app, "POST", "/api/courses", Some(&body)).await;
        if status == StatusCode::CONFLICT {
            continue;
        }
        assert_eq!(status, StatusCode::CREATED, "{created}");
        return created["id"].as_str().unwrap().parse().unwrap();
    }
    panic!("twenty random names in a row were refused as duplicates")
}

/// Both records are edited while the merge waits for their rows. The
/// survivor keeps its own edit and takes the duplicate's.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_merge_folds_what_was_committed_while_it_waited() {
    let app = app().await;
    let (main, duplicate) = (create(&app, "kept").await, create(&app, "gone").await);
    let (status, merged) = call_while_editing(
        &app,
        &[
            (
                "UPDATE courses SET description = 'edited meanwhile' WHERE id = $1",
                main,
            ),
            (
                "UPDATE courses SET name = 'Renamed meanwhile' WHERE id = $1",
                duplicate,
            ),
        ],
        (
            "POST",
            "/api/courses/merge",
            Some(json!({ "main_course_id": main, "duplicate_course_id": duplicate })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let (status, stored) = call(&app, "GET", &format!("/api/courses/{main}"), None).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(stored["description"], "edited meanwhile", "{stored}");
    assert!(
        stored["alternate_names"]
            .to_string()
            .contains("Renamed meanwhile"),
        "{stored}"
    );
    assert_eq!(
        merged["main_course"], stored,
        "the answer is what was stored"
    );
}

/// The history row is part of the merge: when it cannot be written (Postgres
/// refuses a NUL in text), nothing is merged.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_merge_whose_history_row_fails_changes_nothing() {
    let app = app().await;
    let (main, duplicate) = (create(&app, "kept").await, create(&app, "gone").await);
    let (_, before) = call(&app, "GET", &format!("/api/courses/{main}"), None).await;
    let (status, body) = call(
        &app,
        "POST",
        "/api/courses/merge",
        Some(&json!({
            "main_course_id": main,
            "duplicate_course_id": duplicate,
            "merge_reason": "not\u{0}storable",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");

    let (status, _) = call(&app, "GET", &format!("/api/courses/{duplicate}"), None).await;
    assert_eq!(status, StatusCode::OK, "the duplicate is still there");
    let (_, after) = call(&app, "GET", &format!("/api/courses/{main}"), None).await;
    assert_eq!(after, before, "the survivor is unchanged");
}

/// Two deletes at once: the one that waited answers `404` and leaves the
/// first deletion time alone.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_delete_that_waited_on_a_delete_is_404() {
    let app = app().await;
    for base in ["/api/courses", "/fhir/Basic"] {
        let id = create(&app, "raced").await;
        let (status, body) = call_while_editing(
            &app,
            &[(
                "UPDATE courses SET active = false, deleted_at = '2026-01-02T03:04:05Z' WHERE id = $1",
                id,
            )],
            ("DELETE", &format!("{base}/{id}"), None),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{base}: {body}");
        let kept: bool = sqlx::query_scalar(
            "SELECT deleted_at = '2026-01-02T03:04:05Z' FROM courses WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&db().await)
        .await
        .unwrap();
        assert!(kept, "{base}: the first deletion time is kept");
    }
}

/// Create an instance under `course`.
async fn instance(app: &axum::Router, course: Uuid, name: &str) -> Uuid {
    let (status, created) = call(
        app,
        "POST",
        &format!("/api/courses/{course}/instances"),
        Some(&instance_json(course, name)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created["id"].as_str().unwrap().parse().unwrap()
}

fn instance_json(course: Uuid, name: &str) -> Value {
    json!({ "id": Uuid::nil(), "course_id": course, "name": name, "status": "scheduled" })
}

/// The parent check ran before the insert, so an instance created while its
/// course was being merged away stayed under the deleted course.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn an_instance_is_not_created_under_a_course_deleted_meanwhile() {
    let app = app().await;
    let course = create(&app, "gone").await;
    let (status, body) = call_while_editing(
        &app,
        &[(
            "UPDATE courses SET active = false, deleted_at = now() WHERE id = $1",
            course,
        )],
        (
            "POST",
            &format!("/api/courses/{course}/instances"),
            Some(instance_json(course, "Late cohort")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM course_instances WHERE course_id = $1")
            .bind(course)
            .fetch_one(&db().await)
            .await
            .unwrap();
    assert_eq!(left, 0, "nothing was stored");
}

/// A `PUT` or `DELETE` through the old course that waited on the move is a
/// `404`: the update used to write the old `course_id` back, and the delete
/// used to remove the survivor's instance.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_write_through_the_old_course_does_not_reach_a_moved_instance() {
    let app = app().await;
    for method in ["PUT", "DELETE"] {
        let (main, duplicate) = (create(&app, "kept").await, create(&app, "gone").await);
        let id = instance(&app, duplicate, "Spring cohort").await;
        // One bind for both ids: the survivor is found by its own row.
        let mover = db().await;
        sqlx::query("UPDATE courses SET description = $2::uuid::text WHERE id = $1")
            .bind(main)
            .bind(id)
            .execute(&mover)
            .await
            .unwrap();
        let (status, body) = call_while_editing(
            &app,
            &[(
                "UPDATE course_instances
                 SET course_id = (SELECT id FROM courses WHERE description = $1::uuid::text)
                 WHERE id = $1",
                id,
            )],
            (
                method,
                &format!("/api/courses/{duplicate}/instances/{id}"),
                (method == "PUT").then(|| instance_json(duplicate, "Hijacked")),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method}: {body}");
        let (status, body) = call(
            &app,
            "GET",
            &format!("/api/courses/{main}/instances/{id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{method}: {body}");
        assert_eq!(body["name"], "Spring cohort", "{method}");
    }
}
