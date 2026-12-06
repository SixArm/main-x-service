//! The batch scan reaches every record and the pairs an identifier decides
//! (AUD-M22).
//!
//! `#[ignore]`d: boots the app against Postgres.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use course_service::models::course::Course;
use course_service::models::identifier::{CourseIdentifier, IdentifierType};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

/// A title no other course resembles.
fn title() -> String {
    format!("Zq{}", Uuid::new_v4().simple())
}

/// Whether `items` holds the pair `{a, b}`.
fn has_pair(items: &Value, a: Uuid, b: Uuid) -> bool {
    let (a, b) = (a.to_string(), b.to_string());
    items.as_array().is_some_and(|items| {
        items.iter().any(|i| {
            let ids = [i["course_id_a"].as_str(), i["course_id_b"].as_str()];
            ids.contains(&Some(a.as_str())) && ids.contains(&Some(b.as_str()))
        })
    })
}

/// Two courses sharing a DOI under unrelated titles are a pair the scan
/// finds, and an automatic merge in a registry of more than one page
/// leaves no record unread.
#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test deduplicate_coverage -- --ignored"]
async fn the_scan_finds_an_identifier_pair_and_reads_every_page() {
    let (app, state) = common::boot().await;

    let doi = format!("10.5555/{}", Uuid::new_v4().simple());
    let published = || {
        let mut course = Course::new(title());
        course.identifiers = vec![CourseIdentifier {
            property_id: IdentifierType::Doi,
            value: doi.clone(),
            name: None,
            url: None,
        }];
        course
    };
    let create = async |course: Course| {
        state
            .course_repository
            .create(&course)
            .await
            .expect("create")
            .id
    };
    let a = create(published()).await;
    let b = create(published()).await;
    // More than one scan page of records besides the pair.
    for _ in 0..105 {
        create(Course::new(title())).await;
    }

    let request = json!({
        "threshold": 0.50,
        "max_candidates": 10,
        "auto_merge_threshold": 0.50,
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/courses/deduplicate")
                .header("content-type", "application/json")
                .body(Body::from(request.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let body: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        has_pair(&body["review_items"], a, b) || has_pair(&body["auto_merged_items"], a, b),
        "the DOI pair was not found: {body}"
    );
    assert!(
        body["auto_merged"].as_u64() > Some(0),
        "no merge ran: {body}"
    );
    assert_eq!(body["all_records_scanned"], true, "{body}");
    assert_eq!(body["all_pairs_compared"], false, "{body}");
}
