//! A duplicate is still flagged when more records share a name than the
//! name search returns (AUD-M15).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use course_service::app::App;
use course_service::db::{CourseRepository, PgCourseRepository};
use course_service::models::course::Course;
use course_service::search::SearchEngine;
use serde_json::Value;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test same_name_duplicates -- --ignored"]
async fn a_duplicate_outside_the_name_block_is_flagged() {
    let config = course_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let ctx = App::boot_test().await.expect("boot").app_context;
    let name = format!("Chain zq{}", uuid::Uuid::new_v4().simple());
    // Sixty courses with one title, each with its own page and description.
    let one = |i: u32| {
        let mut course = Course::new(&name);
        course.description = Some(format!("Zeta{i} module, cohort Q{i}X, room R{i}"));
        course.url = Some(format!("https://example{i}.test/course/{i}"));
        course.course_code = Some(format!("ZQ{i:03}"));
        course.keywords = vec![format!("keyword{i}"), format!("strand{i}")];
        course.teaches = vec![format!("skill{i}")];
        course
    };

    let repository = PgCourseRepository::new(ctx.db.clone());
    let index = SearchEngine::new(&config.search.index_path).expect("open the index");
    let mut ids = Vec::new();
    for i in 0..60 {
        let stored = repository.create(&one(i)).await.expect("create");
        index.index_course(&stored).expect("index");
        ids.push(stored.id.to_string());
    }
    drop(index);

    // A second boot opens a reader that sees them all.
    let app = App::boot_test()
        .await
        .expect("boot")
        .router
        .expect("router");

    // Which records the name search leaves out is the index's business, so
    // duplicate every one.
    let mut missed = Vec::new();
    for (number, target) in (0u32..).zip(&ids) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/courses/check-duplicates")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&one(number)).expect("json")))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body: Value = serde_json::from_slice(&bytes).expect("json");
        if body[0]["course_id"] != Value::String(target.clone()) {
            missed.push(number);
        }
    }
    assert!(
        missed.is_empty(),
        "duplicates not flagged first: {missed:?}"
    );
}
