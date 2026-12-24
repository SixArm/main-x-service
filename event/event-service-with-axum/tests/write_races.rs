//! Merges and deletes that race another write (repo `tasks.md` UPD-3).
//!
//! A merge read both records before it locked them, so an edit committed in
//! between was overwritten. A soft delete that waited on another delete
//! stamped the row a second time.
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
    for _ in 0..1200 {
        if request.is_finished() {
            break;
        }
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
        let body = json!({
            "id": Uuid::nil(), "active": true, "name": name,
            "start_date": "2026-06-01T18:00:00Z", "end_date": "2026-06-01T20:00:00Z",
            "event_status": "scheduled", "event_attendance_mode": "offline",
            "event_type": "conference", "all_day": false,
        });
        let (status, created) = call(app, "POST", "/api/events", Some(&body)).await;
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
                "UPDATE events SET description = 'edited meanwhile' WHERE id = $1",
                main,
            ),
            (
                "UPDATE events SET name = 'Renamed meanwhile' WHERE id = $1",
                duplicate,
            ),
        ],
        (
            "POST",
            "/api/events/merge",
            Some(json!({ "main_event_id": main, "duplicate_event_id": duplicate })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let (status, stored) = call(&app, "GET", &format!("/api/events/{main}"), None).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(stored["description"], "edited meanwhile", "{stored}");
    assert!(
        stored["alternate_names"]
            .to_string()
            .contains("Renamed meanwhile"),
        "{stored}"
    );
    assert_eq!(
        merged["main_event"], stored,
        "the answer is what was stored"
    );
}

/// Two deletes at once: the one that waited answers `404` and leaves the
/// first deletion time alone.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_delete_that_waited_on_a_delete_is_404() {
    let app = app().await;
    for base in ["/api/events", "/fhir/Appointment"] {
        let id = create(&app, "raced").await;
        let (status, body) = call_while_editing(
            &app,
            &[(
                "UPDATE events SET deleted_at = '2026-01-02T03:04:05Z' WHERE id = $1",
                id,
            )],
            ("DELETE", &format!("{base}/{id}"), None),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{base}: {body}");
        let kept: bool = sqlx::query_scalar(
            "SELECT deleted_at = '2026-01-02T03:04:05Z' FROM events WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&db().await)
        .await
        .unwrap();
        assert!(kept, "{base}: the first deletion time is kept");
    }
}

/// The scan judged the pair proven, then one event's ticket number was
/// corrected before the merge locked it. The merge judges the pair again on
/// what it read under the lock, so nothing is merged and the row stays
/// `pending`.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_pair_edited_out_of_proof_is_not_merged_by_the_scan() {
    let app = app().await;
    let db = db().await;
    let mut ids = [create(&app, "first").await, create(&app, "second").await];
    ids.sort();
    // Past the create path's `409`, as a legacy import would leave them.
    let ticket = format!("TKT-{}", Uuid::new_v4().simple());
    for id in ids {
        sqlx::query("UPDATE events SET name = $2 WHERE id = $1")
            .bind(id)
            .bind(format!("Edited meanwhile {ticket}"))
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO event_identifiers (event_id, identifier_type, system, value)
             VALUES ($1, 'TICKET_NUMBER', 'https://tickets.example.org', $2)",
        )
        .bind(id)
        .bind(&ticket)
        .execute(&db)
        .await
        .unwrap();
    }

    // One page of one probe, the higher id: its candidate is the other, by
    // their ticket. The scan then has only this pair to look at.
    let after: Uuid =
        sqlx::query_scalar("SELECT id FROM events WHERE id < $1 ORDER BY id DESC LIMIT 1")
            .bind(ids[1])
            .fetch_one(&db)
            .await
            .unwrap();

    let (status, scan) = call_while_editing(
        &app,
        &[
            (
                "UPDATE events SET description = 'corrected' WHERE id = $1",
                ids[1],
            ),
            (
                "UPDATE event_identifiers SET value = 'TKT-' || $1::text WHERE event_id = $1",
                ids[1],
            ),
        ],
        (
            "POST",
            "/api/events/deduplicate",
            Some(json!({
                "threshold": 0.9, "auto_merge_threshold": 0.9, "after": after, "limit": 1,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{scan}");
    let ours: Vec<&Value> = scan["review_items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| {
            ids.iter()
                .all(|id| item.to_string().contains(&id.to_string()))
        })
        .collect();
    assert_eq!(ours.len(), 1, "{scan}");
    assert_eq!(ours[0]["status"], "pending", "{}", ours[0]);
    assert_eq!(scan["auto_merge_failed"], 1, "{scan}");
    for id in ids {
        let (status, kept) = call(&app, "GET", &format!("/api/events/{id}"), None).await;
        assert_eq!(status, StatusCode::OK, "both events survive: {kept}");
        assert_eq!(kept["identifiers"].as_array().unwrap().len(), 1, "{kept}");
    }
}
