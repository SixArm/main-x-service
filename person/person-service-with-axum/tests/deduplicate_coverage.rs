//! The batch scan finds a duplicate outside its window and page, and walks
//! the whole registry (AUD-M22).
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
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

/// `POST /api/persons/deduplicate` with `body`.
async fn scan(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons/deduplicate")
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
async fn a_pair_outside_the_window_is_found_and_the_scan_walks_every_page() {
    let config = person_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let ctx = App::boot_test().await.expect("boot").app_context;
    let repository = PgPersonRepository::new(ctx.db.clone());
    let index = SearchEngine::new(&config.search.index_path).expect("open the index");
    let record = |family: &str| {
        let mut person = Person::new(
            HumanName {
                use_type: None,
                family: family.to_string(),
                given: vec!["Ada".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        );
        person.birth_date = NaiveDate::from_ymd_opt(1980, 3, 4);
        person
    };
    let name = format!("Distant zq{}", Uuid::new_v4().simple());
    let mut ids = Vec::new();
    // The duplicates, and enough unrelated records for more than one page.
    let mut names = vec![name.clone(), name];
    names.extend((0..6).map(|_| format!("Filler{}", Uuid::new_v4().simple())));
    for name in &names {
        let stored = repository
            .create(&record(name), &AuditContext::default())
            .await
            .expect("create");
        index.index_person(&stored).expect("index");
        ids.push(stored.id.to_string());
    }
    drop(index);

    // A second boot opens a reader that sees them all.
    let app = App::boot_test()
        .await
        .expect("boot")
        .router
        .expect("router");

    // No window at all: only blocking can bring the two together.
    let mut page = json!({ "threshold": 0.5, "max_candidates": 0, "limit": 5 });
    let (mut found, mut pages) = (false, 0u32);
    loop {
        let (status, body) = scan(&app, page.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        pages += 1;
        assert!(body["persons_scanned"].as_u64() <= Some(5), "{body}");
        assert_eq!(body["all_records_scanned"], false, "{body}");
        assert_eq!(body["all_pairs_compared"], false, "{body}");
        found |= body["review_items"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                let text = item.to_string();
                text.contains(&ids[0]) && text.contains(&ids[1])
            })
        });
        let Some(next) = body["next_after"].as_str() else {
            break;
        };
        assert!(pages < 10_000, "the walk does not end");
        page["after"] = json!(next);
    }
    assert!(found, "the pair was not queued in {pages} pages");
    assert!(pages > 1, "eight records fit in no single page of five");

    let (status, _) = scan(&app, json!({ "after": Uuid::new_v4() })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    for limit in [0, 1001] {
        let (status, _) = scan(&app, json!({ "limit": limit })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{limit}");
    }
}
