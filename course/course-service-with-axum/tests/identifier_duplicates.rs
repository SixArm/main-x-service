//! A course matching a stored one on a deterministic rule is a duplicate
//! candidate whatever it is called (AUD-M17).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use course_service::app::App;
use course_service::db::{CourseRepository, PgCourseRepository};
use course_service::models::course::Course;
use course_service::models::identifier::{CourseIdentifier, IdentifierType};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

/// A title no other course resembles.
fn title() -> String {
    format!("Zq{}", Uuid::new_v4().simple())
}

/// A course carrying `doi`.
fn published(doi: &str) -> Course {
    let mut course = Course::new(title());
    course.identifiers = vec![CourseIdentifier {
        property_id: IdentifierType::Doi,
        value: doi.to_string(),
        name: None,
        url: None,
    }];
    course
}

/// A course `provider` offers as `code`.
fn offered(provider: Uuid, code: &str) -> Course {
    let mut course = Course::new(title());
    course.provider_id = Some(provider);
    course.course_code = Some(code.to_string());
    course
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_shared_identifier_under_another_name_is_flagged() {
    let config = course_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let app = App::boot_test().await.expect("boot");
    let db = app.app_context.db.clone();
    let repository = PgCourseRepository::new(db.clone());
    let router = app.router.expect("router");

    let provider = Uuid::new_v4();
    sqlx::query("INSERT INTO providers (id, name) VALUES ($1, $2)")
        .bind(provider)
        .bind(title())
        .execute(&db)
        .await
        .expect("provider");
    let doi = format!("10.5555/{}", Uuid::new_v4().simple());
    let pairs = [
        (
            "doi",
            published(&doi),
            published(&format!(" {} ", doi.to_uppercase())),
        ),
        (
            "provider and course code",
            offered(provider, "ZQ 101"),
            offered(provider, "zq101"),
        ),
    ];

    let mut missed = Vec::new();
    for (case, stored, probe) in pairs {
        let id = repository
            .create(&stored)
            .await
            .expect("create")
            .id
            .to_string();
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/courses/check-duplicates")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&probe).expect("json")))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK, "{case}");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body: Value = serde_json::from_slice(&bytes).expect("json");
        if body[0]["course_id"] != Value::String(id) {
            missed.push(case);
        }
    }
    assert!(missed.is_empty(), "duplicates not flagged: {missed:?}");
}
