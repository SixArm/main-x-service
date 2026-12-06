#![warn(clippy::pedantic)]

//! AUD-C13: both integrity checks can be walked page by page, so every row
//! can be covered however many there are.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

mod common;

async fn get(app: &axum::Router, uri: String) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let mut value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if value.get("data").is_some() {
        value = value["data"].take();
    }
    (status, value)
}

/// Follow `next_after` from `first` to the end, returning every page.
async fn walk(app: &axum::Router, path: &str, first: &str, limit: u64) -> Vec<Value> {
    let mut after = first.to_string();
    let mut pages = Vec::new();
    loop {
        let (status, page) = get(app, format!("{path}?limit={limit}&after={after}")).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let next = page.get("next_after").expect("a paged report").clone();
        pages.push(page);
        match next {
            Value::Null => return pages,
            Value::String(s) => after = s,
            n => after = n.to_string(),
        }
        assert!(pages.len() < 10_000, "the walk does not end");
    }
}

fn total(pages: &[Value], field: &str) -> i64 {
    pages.iter().map(|p| p[field].as_i64().expect(field)).sum()
}

async fn create(app: &axum::Router) {
    let payload = json!({
        "name": { "family": format!("Paged{}", uuid::Uuid::new_v4().simple()), "given": ["Ann"] },
        "gender": "female",
        "identifiers": [{
            "identifier_type": "SSN",
            "system": "http://hl7.org/fhir/sid/us-ssn",
            "value": format!("SSN-{}", uuid::Uuid::new_v4())
        }]
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn the_record_check_pages_over_every_row() {
    let app = common::create_test_router().await;
    for _ in 0..5 {
        create(&app).await;
    }
    let db = common::db().await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM persons")
        .fetch_one(&db)
        .await
        .unwrap();
    let limit = u64::try_from(rows / 3 + 1).unwrap().min(500);
    let pages = walk(
        &app,
        "/api/records/verify",
        "00000000-0000-0000-0000-000000000000",
        limit,
    )
    .await;
    assert!(pages.len() > 1, "more than one page");
    assert_eq!(total(&pages, "records"), rows);
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn the_audit_check_pages_over_every_row() {
    let app = common::create_test_router().await;
    for _ in 0..5 {
        create(&app).await;
    }
    let db = common::db().await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(&db)
        .await
        .unwrap();
    let limit = u64::try_from(rows / 3 + 1).unwrap().min(10_000);
    let pages = walk(&app, "/api/audit/verify", "0", limit).await;
    assert!(pages.len() > 1, "more than one page");
    assert_eq!(total(&pages, "rows"), rows);

    // Paging finds exactly the breaks one pass over everything finds.
    let (_, whole) = get(&app, "/api/audit/verify?limit=10000".to_string()).await;
    if rows <= 10_000 {
        let seqs = |reports: &[Value]| {
            reports
                .iter()
                .flat_map(|r| r["breaks"].as_array().unwrap().iter())
                .map(|b| (b["seq"].as_i64().unwrap(), b["kind"].to_string()))
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(seqs(&pages), seqs(std::slice::from_ref(&whole)));
    }

    // A cursor naming no row is refused: its link could not be checked.
    let (status, _) = get(&app, "/api/audit/verify?after=999999999999".to_string()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
