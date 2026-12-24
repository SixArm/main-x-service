//! Merges and deletes that race another write (repo `tasks.md` UPD-3).
//!
//! A merge read both records before it locked them, so an edit committed in
//! between was overwritten. A soft delete that waited on another delete
//! stamped the row a second time.
//! The merge-history row was written after the merge had
//! committed.
//!
//! `#[ignore]`d — run with `DB_URL=… cargo test --test write_races -- --ignored`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

async fn app() -> axum::Router {
    let config = place_service::config::Config::from_env().expect("load config from env");
    std::fs::create_dir_all(&config.search.index_path).expect("create search index dir");
    <place_service::app::App as axa_test::TestApp>::boot_test()
        .await
        .expect("boot the app: set DB_URL to a running PostgreSQL")
        .router
        .expect("boot_test builds the router")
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

/// Create a record under a random name. Two random names are now and then
/// alike enough for the duplicate check's `409`, so that one is retried.
async fn create(app: &axum::Router, label: &str) -> Uuid {
    for _ in 0..20 {
        let name = format!("{} {label}", Uuid::new_v4().simple());
        let body = json!({ "name": name });
        let (status, created) = call(app, "POST", "/api/places", Some(&body)).await;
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
                "UPDATE places SET description = 'edited meanwhile' WHERE id = $1",
                main,
            ),
            (
                "UPDATE places SET name = 'Renamed meanwhile' WHERE id = $1",
                duplicate,
            ),
        ],
        (
            "POST",
            "/api/places/merge",
            Some(json!({ "main_place_id": main, "duplicate_place_id": duplicate })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let (status, stored) = call(&app, "GET", &format!("/api/places/{main}"), None).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(stored["description"], "edited meanwhile", "{stored}");
    assert!(
        stored["alternate_name"]
            .to_string()
            .contains("Renamed meanwhile"),
        "{stored}"
    );
    assert_eq!(
        merged["main_place"], stored,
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
    let (_, before) = call(&app, "GET", &format!("/api/places/{main}"), None).await;
    let (status, body) = call(
        &app,
        "POST",
        "/api/places/merge",
        Some(&json!({
            "main_place_id": main,
            "duplicate_place_id": duplicate,
            "merge_reason": "not\u{0}storable",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");

    let (status, _) = call(&app, "GET", &format!("/api/places/{duplicate}"), None).await;
    assert_eq!(status, StatusCode::OK, "the duplicate is still there");
    let (_, after) = call(&app, "GET", &format!("/api/places/{main}"), None).await;
    assert_eq!(after, before, "the survivor is unchanged");
}

/// Two deletes at once: the one that waited answers `404` and leaves the
/// first deletion time alone.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_delete_that_waited_on_a_delete_is_404() {
    let app = app().await;
    for base in ["/api/places", "/fhir/Location"] {
        let id = create(&app, "raced").await;
        let (status, body) = call_while_editing(
            &app,
            &[(
                "UPDATE places SET is_deleted = true, deleted_at = '2026-01-02T03:04:05Z' WHERE id = $1",
                id,
            )],
            ("DELETE", &format!("{base}/{id}"), None),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{base}: {body}");
        let kept: bool = sqlx::query_scalar(
            "SELECT deleted_at = '2026-01-02T03:04:05Z' FROM places WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&db().await)
        .await
        .unwrap();
        assert!(kept, "{base}: the first deletion time is kept");
    }
}
