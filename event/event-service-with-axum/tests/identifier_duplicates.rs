//! An event with a stored one's external identifier is compared with it even
//! when name and date search would not find it (AUD-M17).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{Duration, TimeZone, Utc};
use event_service::app::App;
use event_service::db::{EventRepository, PgEventRepository};
use event_service::models::Event;
use event_service::models::identifier::{Identifier, IdentifierType};
use serde_json::Value;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_shared_identifier_under_another_name_is_flagged() {
    let config = event_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let app = App::boot_test().await.expect("boot");
    let repository = PgEventRepository::new(app.app_context.db.clone());
    let router = app.router.expect("router");

    let unique = uuid::Uuid::new_v4().simple().to_string();
    // One listing, then re-entered ten minutes later, past midnight. The name
    // search looks only at the probe's calendar day, so only the identifier
    // finds the first. A pair moved further is compared too, but the
    // matcher's score decides whether it is flagged.
    let late = Utc.with_ymd_and_hms(2027, 5, 4, 23, 55, 0).unwrap();
    let listing = |minutes: i64| {
        let mut event = Event::new(
            format!("Summit zq{unique}"),
            late + Duration::minutes(minutes),
        );
        event.description = Some("The annual summit".into());
        event.url = Some(format!("https://example.test/{unique}"));
        event.identifiers = vec![Identifier {
            use_type: None,
            identifier_type: IdentifierType::ExternalRef,
            system: "https://www.eventbrite.com".into(),
            value: unique.clone(),
            assigner: None,
        }];
        event
    };
    let pairs = [("moved past midnight", listing(0), listing(10))];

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
                    .uri("/api/events/check-duplicates")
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
        if body["potential_matches"][0]["event"]["id"] != Value::String(id) {
            missed.push(case);
        }
    }
    assert!(missed.is_empty(), "duplicates not flagged: {missed:?}");
}

/// `POST path` with a JSON body, answered `200`.
async fn post(router: &axum::Router, path: &str, body: Vec<u8>) -> Value {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json")
}

/// Above every score the pairs below reach, so only their evidence can queue
/// them.
const SCAN_THRESHOLD: f64 = 0.9;

/// Runs the batch scan over every record, a page at a time.
async fn scan_all(router: &axum::Router) {
    let mut after = Value::Null;
    loop {
        // An `auto_merge_threshold` below `threshold` must not let a pair
        // queued only on its evidence be merged.
        let mut request = serde_json::json!({
            "max_candidates": 50,
            "threshold": SCAN_THRESHOLD,
            "auto_merge_threshold": 0.1,
        });
        if !after.is_null() {
            request["after"] = after.clone();
        }
        let body = post(
            router,
            "/api/events/deduplicate",
            serde_json::to_vec(&request).expect("json"),
        )
        .await;
        after = body["next_after"].clone();
        if after.is_null() {
            return;
        }
    }
}

// AUD-M18: evidence that proves two records are one event flags them for
// review however low the score, and never merges them by itself.
#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_proven_pair_under_the_threshold_is_queued_for_review() {
    let config = event_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let app = App::boot_test().await.expect("boot");
    let db = app.app_context.db.clone();
    let repository = PgEventRepository::new(db.clone());
    let router = app.router.expect("router");

    let start = Utc.with_ymd_and_hms(2028, 3, 7, 9, 0, 0).unwrap();
    let listing = |name: String, shared: &str, hours: i64| {
        let mut event = Event::new(name, start + Duration::hours(hours));
        event.identifiers = vec![Identifier {
            use_type: None,
            identifier_type: IdentifierType::ExternalRef,
            system: "https://www.eventbrite.com".into(),
            value: shared.to_string(),
            assigner: None,
        }];
        event
    };
    // The same listing moved four hours the same day.
    let moved = uuid::Uuid::new_v4().simple().to_string();
    let title = format!("Forum zq{moved}");
    let pairs = [(
        "moved four hours",
        listing(title.clone(), &moved, 0),
        listing(title, &moved, 4),
    )];

    let mut missed = Vec::new();
    let mut stored_pairs = Vec::new();
    for (case, first, second) in pairs {
        let mut ids = Vec::new();
        for event in [&first, &second] {
            ids.push(repository.create(event).await.expect("create").id);
        }
        let mut probe = second.clone();
        probe.id = ids[1];
        let body = post(
            &router,
            "/api/events/check-duplicates",
            serde_json::to_vec(&probe).expect("json"),
        )
        .await;
        let found = &body["potential_matches"][0];
        if found["event"]["id"] != Value::String(ids[0].to_string()) {
            missed.push(format!("{case}: check-duplicates"));
        }
        stored_pairs.push((case, ids[0], ids[1]));
    }

    scan_all(&router).await;
    for (case, a, b) in stored_pairs {
        let row: Option<(String, f64)> = sqlx::query_as(
            "SELECT status, match_score FROM review_queue \
             WHERE (record_id_a = $1 AND record_id_b = $2) \
                OR (record_id_a = $2 AND record_id_b = $1)",
        )
        .bind(a)
        .bind(b)
        .fetch_optional(&db)
        .await
        .expect("review queue");
        match row {
            Some((status, score)) => {
                assert_eq!(status, "pending", "{case} scored {score}");
                assert!(
                    score < SCAN_THRESHOLD,
                    "{case} no longer tests a low score: {score}"
                );
            }
            None => missed.push(format!("{case}: deduplicate")),
        }
    }
    assert!(missed.is_empty(), "proven pairs not flagged: {missed:?}");
}
