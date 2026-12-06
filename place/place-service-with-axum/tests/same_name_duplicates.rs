//! A duplicate is still flagged when more records share its name than the
//! name search returns (AUD-M12).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use place_service::app::App;
use place_service::db::{PgPlaceRepository, PlaceRepository};
use place_service::models::address::PostalAddress;
use place_service::models::place::Place;
use place_service::search::SearchEngine;
use serde_json::Value;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test same_name_duplicates -- --ignored"]
async fn a_duplicate_outside_the_name_block_is_flagged() {
    let config = place_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let ctx = App::boot_test().await.expect("boot").app_context;
    let name = format!("Chain zq{}", uuid::Uuid::new_v4().simple());
    let shop = |i: u32| {
        let mut place = Place::new(&name);
        place.telephone = Some(format!("+1-555-010-{i:04}"));
        let mut address = PostalAddress::new();
        address.street_address = Some(format!("{} Zeta{i} Road", 100 + i));
        address.postal_code = Some(format!("ZZ{i} {i}QQ"));
        address.address_locality = Some(format!("Town{i}"));
        place.address = Some(address);
        place
    };

    // Sixty namesakes, indexed oldest first, as sixty creates would be.
    let repository = PgPlaceRepository::new(ctx.db.clone());
    let index = SearchEngine::new(&config.search.index_path).expect("open the index");
    let mut ids = Vec::new();
    for i in 0..60 {
        let stored = repository.create(&shop(i)).await.expect("create");
        index.index_place(&stored).expect("index");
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
                    .uri("/api/places/check-duplicates")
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
        if body["candidates"][0]["place"]["id"] != Value::String(target.clone()) {
            missed.push(number);
        }
    }
    assert!(
        missed.is_empty(),
        "duplicates not flagged first: {missed:?}"
    );
}
