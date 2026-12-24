#![warn(clippy::pedantic)]
#![allow(unsafe_code)]

//! An erasure is announced (UPD-4): an `unlinked` event for each
//! cross-service edge it withdraws, and a `deleted` one if the record was
//! live. Without them the link graph keeps the edges.
//!
//! `#[ignore]`d: needs PostgreSQL via `DB_URL`. Its own binary, because the
//! event transport is read once per process.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use person_service::compliance::erasure::TOMBSTONE_NAME;
use person_service::compliance::retention::{self, RetentionPolicy};
use person_service::db::AuditContext;
use person_service::models::Person;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn call(app: &axum::Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Give the person `id` an edge with a `role`, returning its id and target.
async fn link(app: &axum::Router, id: Uuid) -> (String, String) {
    let to = format!("worker:{}", Uuid::new_v4());
    let (status, link) = call(
        app,
        "POST",
        &format!("/api/persons/{id}/links"),
        json!({ "to_ref": to, "kind": "same_identity", "role": "Secret role" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{link}");
    (link["id"].as_str().unwrap().to_string(), to)
}

/// The kinds and payloads of the outbox rows about `id`, oldest first.
async fn events(db: &PgPool, id: Uuid) -> Vec<(String, Value)> {
    sqlx::query_as("SELECT kind, payload FROM event_outbox WHERE entity_pid = $1 ORDER BY id")
        .bind(id)
        .fetch_all(db)
        .await
        .unwrap()
}

/// `rows` ends with one `unlinked` for `edge` and one `deleted`, under the
/// tombstone name, and none of them names a role.
fn assert_announced(id: Uuid, rows: &[(String, Value)], edge: &(String, String)) {
    let kinds: Vec<&str> = rows.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "created", "linked", "unlinked", "linked", "unlinked", "deleted"
        ]
    );
    for (_, payload) in rows {
        assert_eq!(payload["name"], TOMBSTONE_NAME, "{payload}");
        assert!(payload["data"]["role"].is_null(), "{payload}");
    }
    let unlinked = &rows[4].1;
    assert_eq!(unlinked["pid"], id.to_string());
    assert_eq!(unlinked["data"]["edge_id"], edge.0.as_str());
    assert_eq!(unlinked["data"]["to_ref"], edge.1.as_str());
    assert_eq!(rows[5].1["pid"], id.to_string());
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn an_erasure_enqueues_unlinked_and_deleted() {
    // SAFETY: set before the app boots or any other thread reads it.
    unsafe { std::env::set_var("PERSON_EVENT_TRANSPORT", "outbox") };
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let run = Uuid::new_v4().simple().to_string();
    let mut people = Vec::new();
    for route in ["Erased", "Swept"] {
        // Dead for longer than any retention age in the schedule below.
        let record: Person = serde_json::from_value(json!({
            "name": { "family": format!("{route}{run}"), "given": ["Ann"] },
            "gender": "female",
            "deceased": true,
            "deceased_datetime": "1990-01-01T00:00:00Z",
        }))
        .unwrap();
        let id = state
            .person_repository
            .create(&record, &AuditContext::default())
            .await
            .unwrap()
            .id;
        // The first edge is withdrawn before the erasure, which must not
        // announce it a second time.
        let (gone, _) = link(&app, id).await;
        let uri = format!("/api/persons/{id}/links/{gone}");
        let (status, body) = call(&app, "DELETE", &uri, json!({})).await;
        assert!(status.is_success(), "{status}: {body}");
        people.push((id, link(&app, id).await));
    }
    let [(erased, erased_edge), (swept, swept_edge)] = &people[..] else {
        unreachable!()
    };

    let uri = format!("/api/persons/{erased}/erase");
    let (status, outcome) = call(&app, "POST", &uri, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    assert_eq!(outcome["links_withdrawn"], 1, "{outcome}");
    // The erasure's own events are not among the rows it clears.
    assert_eq!(outcome["outbox_rows_cleared"], 4, "{outcome}");
    assert!(outcome.get("unlinked").is_none(), "{outcome}");
    let rows = events(&state.db, *erased).await;
    assert_announced(*erased, &rows, erased_edge);

    // Erasing it again withdraws and deletes nothing, so it says nothing.
    let (status, _) = call(&app, "POST", &uri, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events(&state.db, *erased).await.len(), rows.len());

    let policy = RetentionPolicy {
        deceased_days: Some(365),
        batch_size: 10_000,
        ..RetentionPolicy::default()
    };
    retention::sweep(&state.db, None, None, &policy, false)
        .await
        .unwrap();
    assert_announced(*swept, &events(&state.db, *swept).await, swept_edge);
}
