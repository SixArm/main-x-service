//! A duplicate is still flagged when more records share a family name and
//! birth year than the name search returns (AUD-M15).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::NaiveDate;
use person_service::app::App;
use person_service::db::{AuditContext, PersonRepository, PgPersonRepository};
use person_service::models::{Gender, HumanName, Person};
use person_service::search::SearchEngine;
use serde_json::Value;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test same_name_duplicates -- --ignored"]
async fn a_duplicate_outside_the_name_block_is_flagged() {
    let config = person_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let ctx = App::boot_test().await.expect("boot").app_context;
    let family = format!("Zq{}", uuid::Uuid::new_v4().simple());
    // One family name, one birth year, sixty different people.
    let someone = |i: u32| {
        let mut person = Person::new(
            HumanName {
                use_type: None,
                family: family.clone(),
                given: vec![format!("Given{i}")],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Unknown,
        );
        person.birth_date = NaiveDate::from_ymd_opt(1980, 1 + i / 28, 1 + i % 28);
        person
    };

    let repository = PgPersonRepository::new(ctx.db.clone());
    let index = SearchEngine::new(&config.search.index_path).expect("open the index");
    let mut ids = Vec::new();
    for i in 0..60 {
        let stored = repository
            .create(&someone(i), &AuditContext::default())
            .await
            .expect("create");
        index.index_person(&stored).expect("index");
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
                    .uri("/api/persons/check-duplicates")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&someone(number)).expect("json"),
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body: Value = serde_json::from_slice(&bytes).expect("json");
        if body["potential_matches"][0]["person"]["id"] != Value::String(target.clone()) {
            missed.push(number);
        }
    }
    assert!(
        missed.is_empty(),
        "duplicates not flagged first: {missed:?}"
    );
}
