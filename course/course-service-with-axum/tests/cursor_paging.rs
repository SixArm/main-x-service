#![warn(clippy::pedantic)]
//! `GET /api/courses/search` (with and without `q`) and
//! `GET /api/courses/review-queue` page by signed cursor: following
//! `Link: rel="next"` reaches each row once, and a `limit` above the maximum
//! or a cursor the service did not sign is a `422`. `#[ignore]`d on
//! `PostgreSQL` like the rest of the suite.

mod common;

use std::collections::HashMap;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header::LINK},
};
use course_service::models::{NewReviewItem, canonical_pair};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

/// `(status, next, body)` of one `GET`.
async fn get(app: &Router, uri: &str) -> (StatusCode, Option<String>, Value) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let next = response.headers().get(LINK).map(|link| {
        let link = link.to_str().unwrap();
        let (target, rel) = link.split_once('>').expect("a Link header");
        assert!(rel.contains("rel=\"next\""), "{link}");
        target.trim_start_matches('<').to_string()
    });
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, next, body)
}

/// Follow `next` from `first`, counting each item's `field`.
async fn walk(app: &Router, first: String, field: &str, max_page: usize) -> HashMap<String, usize> {
    let mut seen = HashMap::new();
    let mut next = Some(first);
    while let Some(uri) = next.take() {
        let (status, following, body) = get(app, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        let items = body["items"].as_array().expect("items");
        assert!(items.len() <= max_page, "{uri}");
        for item in items {
            let value = item[field].as_str().expect("field").to_owned();
            *seen.entry(value).or_default() += 1;
        }
        next = following;
    }
    seen
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn following_next_reaches_every_search_hit_once() {
    let (app, state) = common::boot().await;
    let token = Uuid::new_v4().simple().to_string();
    let mut seeded = Vec::new();
    for n in 0..5 {
        let name = format!("{token} part {n}");
        seeded.push(common::seed_course(&state, &name).await.to_string());
    }

    let first = format!("/api/courses/search?q={token}&limit=2");
    let seen = walk(&app, first, "id", 2).await;
    for id in &seeded {
        assert_eq!(seen.get(id), Some(&1), "course {id} seen once");
    }
    assert_eq!(seen.len(), seeded.len());
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn the_unfiltered_listing_names_its_next_page() {
    let (app, state) = common::boot().await;
    for _ in 0..2 {
        common::seed_course(&state, &common::unique_name("listing")).await;
    }
    let (status, next, body) = get(&app, "/api/courses/search?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = body["items"][0]["id"].clone();
    let next = next.expect("more rows follow");
    let (status, _, body) = get(&app, &next).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_ne!(body["items"][0]["id"], first);
}

/// More than one maximum page, so the walk must follow a cursor.
const SEEDED: usize = 520;

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn following_next_reaches_every_review_pair_past_one_page() {
    let (app, state) = common::boot().await;
    // Pairs reference stored courses, and 33 of them make 528 pairs.
    let mut courses = Vec::new();
    for _ in 0..33 {
        courses.push(common::seed_course(&state, &common::unique_name("pair")).await);
    }
    let pairs = courses
        .iter()
        .enumerate()
        .flat_map(|(i, a)| courses[i + 1..].iter().map(move |b| (*a, *b)));
    let items: Vec<NewReviewItem> = pairs
        .take(SEEDED)
        .map(|(x, y)| {
            let (a, b) = canonical_pair(x, y);
            NewReviewItem {
                course_id_a: a,
                course_id_b: b,
                match_score: 0.9,
                match_quality: "probable".into(),
                detection_method: "cursor_paging".into(),
                score_breakdown: None,
                evidence: None,
                status: course_service::models::ReviewStatus::Pending,
            }
        })
        .collect();
    assert_eq!(items.len(), SEEDED);
    let seeded: Vec<(String, String)> = items
        .iter()
        .map(|i| (i.course_id_a.to_string(), i.course_id_b.to_string()))
        .collect();
    state
        .course_repository
        .upsert_review_items(&items)
        .await
        .expect("seed the review queue");

    let first = "/api/courses/review-queue?status=Pending&limit=500".to_owned();
    // One row per pair, named by both its courses.
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut next = Some(first);
    let mut pages = 0;
    while let Some(uri) = next.take() {
        let (status, following, body) = get(&app, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        let items = body["items"].as_array().expect("items");
        assert!(items.len() <= 500, "{uri}");
        for item in items {
            let a = item["course_id_a"].as_str().expect("a").to_owned();
            let b = item["course_id_b"].as_str().expect("b").to_owned();
            *seen.entry((a, b)).or_default() += 1;
        }
        pages += 1;
        next = following;
    }
    assert!(pages >= 2, "{SEEDED} rows need at least two pages of 500");
    for pair in &seeded {
        assert_eq!(seen.get(pair), Some(&1), "pair {pair:?} seen once");
    }
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn a_limit_above_the_maximum_or_a_forged_cursor_is_a_422() {
    let app = common::create_test_router().await;
    for uri in [
        "/api/courses/search?limit=501",
        "/api/courses/search?q=x&limit=0",
        "/api/courses/search?cursor=made-up",
        "/api/courses/review-queue?limit=501",
        "/api/courses/review-queue?limit=0",
        "/api/courses/review-queue?cursor=made-up",
    ] {
        let (status, _, body) = get(&app, uri).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {body}");
    }
}
