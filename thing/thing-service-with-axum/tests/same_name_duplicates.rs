//! A duplicate is still flagged when more records share its name than the
//! name search returns (AUD-M12).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use thing_service::app::App;
use thing_service::db::{PgThingRepository, ThingRepository};
use thing_service::models::thing::Thing;
use thing_service::search::SearchEngine;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test same_name_duplicates -- --ignored"]
async fn a_duplicate_outside_the_name_block_is_flagged() {
    let config = thing_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let ctx = App::boot_test().await.expect("boot").app_context;
    let name = format!("Chain zq{}", uuid::Uuid::new_v4().simple());
    let shop = |i: u32| {
        let mut thing = Thing::new(&name);
        thing.description = Some(format!("Zeta{i} widget, batch Q{i}X, shelf R{i}"));
        thing.url = Some(format!("https://example{i}.test/item/{i}"));
        thing
    };

    // Sixty namesakes, indexed oldest first, as sixty creates would be.
    let repository = PgThingRepository::new(ctx.db.clone());
    let index = SearchEngine::new(&config.search.index_path).expect("open the index");
    let mut ids = Vec::new();
    for i in 0..60 {
        let stored = repository.create(&shop(i)).await.expect("create");
        index.index_thing(&stored).expect("index");
        ids.push(stored.id.to_string());
    }
    drop(index);

    // A second boot opens a reader that sees all sixty.
    let app = App::boot_test()
        .await
        .expect("boot")
        .router
        .expect("router");

    // Which records the name search leaves out is the index's business, so
    // duplicate every one: with only 50 name hits, ten at least would fail.
    let mut missed = Vec::new();
    for (number, target) in (0u32..).zip(&ids) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/things/check-duplicates")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&shop(number)).expect("json")))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body: Value = serde_json::from_slice(&bytes).expect("json");
        if body["candidates"][0]["thing"]["id"] != Value::String(target.clone()) {
            missed.push(number);
        }
    }
    assert!(
        missed.is_empty(),
        "duplicates not flagged first: {missed:?}"
    );
}
