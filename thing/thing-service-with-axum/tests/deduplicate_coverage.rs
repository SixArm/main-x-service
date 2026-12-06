//! The batch scan reaches a duplicate more than one page of records away
//! (AUD-M22).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use thing_service::app::App;
use thing_service::db::{PgThingRepository, ThingRepository};
use thing_service::models::thing::Thing;
use thing_service::search::SearchEngine;
use tower::ServiceExt;
use uuid::Uuid;

/// `POST /api/things/deduplicate` with `body`.
async fn scan(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/things/deduplicate")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test deduplicate_coverage -- --ignored"]
async fn a_pair_more_than_a_page_apart_is_found_and_the_scan_continues() {
    let config = thing_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let ctx = App::boot_test().await.expect("boot").app_context;
    let repository = PgThingRepository::new(ctx.db.clone());
    let index = SearchEngine::new(&config.search.index_path).expect("open the index");
    let create = async |name: &str| {
        let stored = repository.create(&Thing::new(name)).await.expect("create");
        index.index_thing(&stored).expect("index");
        stored.id
    };
    let name = format!("Distant zq{}", Uuid::new_v4().simple());
    let old = create(&name).await;
    // More than a page of unrelated records between the two.
    for _ in 0..10 {
        create(&format!("Filler {}", Uuid::new_v4().simple())).await;
    }
    let new = create(&name).await;
    drop(index);

    // A second boot opens a reader that sees them all.
    let app = App::boot_test()
        .await
        .expect("boot")
        .router
        .expect("router");

    // A threshold only the identical names reach.
    let page = json!({ "threshold": 0.99, "max_candidates": 5 });
    let (status, first) = scan(&app, page.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (a, b) = (old.to_string(), new.to_string());
    let found = first["review_items"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            let text = item.to_string();
            text.contains(&a) && text.contains(&b)
        })
    });
    assert!(found, "the distant pair was not queued: {first}");
    assert_eq!(first["things_scanned"], 5);
    assert_eq!(first["all_records_scanned"], false);
    assert_eq!(first["all_pairs_compared"], false);
    let next = first["next_after"].as_str().expect("no way to continue");

    let mut continued = page.clone();
    continued["after"] = json!(next);
    let (status, second) = scan(&app, continued).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert!(second["things_scanned"].as_u64() > Some(0), "{second}");
    assert_eq!(second["all_records_scanned"], false, "a continuation");

    let (status, _) = scan(&app, json!({ "after": Uuid::new_v4() })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = scan(&app, json!({ "max_candidates": 0 })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
