#![warn(clippy::pedantic)]
//! `GET /api/events`: the newest-first, keyword-filtered, cursor-paged
//! listing (AUD-C10). Requires a running `PostgreSQL` via `DB_URL`.

mod common;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header::LINK},
};
use chrono::{Duration, TimeZone, Utc};
use event_service::db::repositories::{EventRepository, PgEventRepository};
use event_service::models::Event;
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

async fn get(app: &Router, uri: &str) -> (StatusCode, Option<String>, Value) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let next = response.headers().get(LINK).map(|link| {
        let link = link.to_str().unwrap();
        let (url, rel) = link.split_once('>').expect("a Link header");
        assert!(rel.contains("rel=\"next\""), "{link}");
        url.trim_start_matches('<').to_string()
    });
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, next, body)
}

/// Store one event directly, past the create-time duplicate check.
async fn seed(repo: &PgEventRepository, keyword: &str, minute: i64) -> Uuid {
    let start = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap() + Duration::minutes(minute);
    let mut event = Event::new(format!("Listing {}", Uuid::new_v4()), start);
    event.keywords = vec!["listing".into(), keyword.into()];
    repo.create(&event).await.expect("seed").id
}

fn ids(body: &Value) -> Vec<Uuid> {
    body.as_array()
        .unwrap_or_else(|| panic!("a bare array, got {body}"))
        .iter()
        .map(|event| event["id"].as_str().unwrap().parse().unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_keyword_listing_is_newest_first_and_walks_by_cursor() {
    let app = common::create_test_router().await;
    let repo = PgEventRepository::new(common::create_test_app_state().await.db);
    let keyword = format!("folder_id={}", Uuid::new_v4());

    // Stored out of order, so neither insertion nor id order would pass.
    let middle = seed(&repo, &keyword, 2).await;
    let oldest = seed(&repo, &keyword, 1).await;
    let newest = seed(&repo, &keyword, 3).await;
    let deleted = seed(&repo, &keyword, 4).await;
    repo.delete(&deleted).await.unwrap();
    // Not carrying the keyword, however new.
    seed(&repo, "folder_id=other", 9).await;

    let encoded = keyword.replace('=', "%3D");
    let (status, next, body) = get(&app, &format!("/api/events?keyword={encoded}&limit=2")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec![newest, middle]);

    // The path a client follows (case-folder follows no other).
    let next = next.expect("more rows follow");
    assert!(next.starts_with("/api/events?"), "{next}");
    let (status, last, body) = get(&app, &next).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec![oldest]);
    assert_eq!(last, None);

    // A prefix of the keyword is not the keyword.
    let (_, _, body) = get(&app, "/api/events?keyword=folder_id").await;
    assert_eq!(ids(&body), Vec::<Uuid>::new());
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_listing_refuses_what_it_did_not_sign_or_cannot_serve() {
    let app = common::create_test_router().await;
    let repo = PgEventRepository::new(common::create_test_app_state().await.db);
    let keyword = format!("k-{}", Uuid::new_v4());
    seed(&repo, &keyword, 1).await;
    seed(&repo, &keyword, 2).await;

    let (_, next, _) = get(&app, &format!("/api/events?keyword={keyword}&limit=1")).await;
    // The cursor carried to another filter.
    let carried = next.unwrap().replace(&keyword, "listing");
    for uri in [
        carried.as_str(),
        "/api/events?cursor=made-up",
        "/api/events?limit=501",
        "/api/events?limit=0",
        &format!("/api/events?keyword={}", "k".repeat(513)),
    ] {
        let (status, _, body) = get(&app, uri).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {body}");
    }

    // The newest events, with no filter.
    let (status, _, body) = get(&app, "/api/events?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body).len(), 1);
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_search_pages_only_by_a_cursor_the_service_signed() {
    let app = common::create_test_router().await;
    for uri in [
        "/api/events/search?q=x&limit=501",
        "/api/events/search?q=x&limit=0",
        "/api/events/search?q=x&cursor=made-up",
    ] {
        let (status, _, body) = get(&app, uri).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {body}");
    }
    let (status, _, body) = get(&app, "/api/events/search?q=x&limit=500").await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
