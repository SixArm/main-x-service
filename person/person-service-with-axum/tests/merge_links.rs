#![warn(clippy::pedantic)]
#![allow(unsafe_code)]

//! A merge moves the duplicate's cross-service links to the survivor
//! (AUD-M24).
//!
//! `#[ignore]`d: needs PostgreSQL via `DB_URL`. Its own binary, because the
//! event transport is read once per process.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use person_service::db::AuditContext;
use person_service::models::Person;
use serde_json::{Value, json};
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

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_merge_moves_the_duplicates_links_to_the_survivor() {
    // SAFETY: set before the app boots or any other thread reads it.
    unsafe { std::env::set_var("PERSON_EVENT_TRANSPORT", "outbox") };
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let db = common::db().await;
    let run = Uuid::new_v4().simple().to_string();
    let record = |family: String, birth: &str| -> Person {
        serde_json::from_value(json!({
            "name": { "family": family, "given": ["Ann"] },
            "gender": "female",
            "birth_date": birth,
        }))
        .unwrap()
    };
    let ctx = AuditContext::default();
    let main = state
        .person_repository
        .create(&record(format!("Main{run}"), "1980-01-01"), &ctx)
        .await
        .unwrap();
    let dup = state
        .person_repository
        .create(&record(format!("Dup{run}"), "1951-11-30"), &ctx)
        .await
        .unwrap();

    let other = "worker";
    let only_dup = format!("{other}:{}", Uuid::new_v4());
    let both = format!("{other}:{}", Uuid::new_v4());
    let mut ids = Vec::new();
    for (from, to) in [(dup.id, &only_dup), (dup.id, &both), (main.id, &both)] {
        let (status, link) = call(
            &app,
            "POST",
            &format!("/api/persons/{from}/links"),
            json!({ "to_ref": to, "kind": "same_identity" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{link}");
        ids.push(link["id"].as_str().unwrap().to_string());
    }

    let (status, merged) = call(
        &app,
        "POST",
        "/api/persons/merge",
        json!({ "main_person_id": main.id, "duplicate_person_id": dup.id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let (_, links) = call(
        &app,
        "GET",
        &format!("/api/persons/{}/links", main.id),
        json!({}),
    )
    .await;
    let mut held: Vec<&str> = links
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    held.sort_unstable();
    let mut expected = vec![ids[0].as_str(), ids[2].as_str()];
    expected.sort_unstable();
    assert_eq!(held, expected, "{links}");

    // The events after the merge: the moved edge, then the withdrawn one.
    let events: Vec<(String, String)> = sqlx::query_as(
        "SELECT payload->>'kind', payload->'data'->>'edge_id' FROM event_outbox
         WHERE payload->>'pid' IN ($1, $2) AND payload->'data' IS NOT NULL
           AND id > (SELECT id FROM event_outbox
                     WHERE payload->>'merged_from' = $2)
         ORDER BY id",
    )
    .bind(main.id.to_string())
    .bind(dup.id.to_string())
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            ("linked".to_string(), ids[0].clone()),
            ("unlinked".to_string(), ids[1].clone()),
        ]
    );
}
