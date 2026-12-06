//! `POST /api/places/deduplicate` persists the matcher's own
//! per-component `score_breakdown`, and `GET /api/places/review-queue`
//! returns it (spec §13 T-14; the sibling of thing-service's identical
//! T-12).
//!
//! Before this, `handlers::deduplicate` always wrote
//! `NewReviewItem { score_breakdown: None, .. }` even though the
//! `MatchResult` computed for each pair carries a real per-field
//! breakdown, and the wire type `ReviewQueueItem` had no
//! `score_breakdown` field at all — so the stored `JSONB` column
//! existed but nothing ever wrote or read it.
//!
//! `#[ignore]`d — run explicitly with
//! `DB_URL=… cargo test --test review_queue_score_breakdown -- --ignored`.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use place_service::app::App;
use place_service::config::Config;
use place_service::db::{PlaceRepository, create_connection};
use place_service::models::place::Place;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Build the real router against the environment-configured database and
/// a temp search index — same construction `api_integration_test.rs` uses.
async fn test_router() -> axum::Router {
    let config = Config::from_env().expect("load config from env");
    std::fs::create_dir_all(&config.search.index_path).expect("create search index dir");
    App::boot_test()
        .await
        .expect("boot the app: set DB_URL to a running PostgreSQL")
        .router
        .expect("boot_test builds the router")
}

async fn post(app: &axum::Router, uri: &str, body: &Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

/// True when a review item's pair (order-insensitive) is exactly `{a, b}`.
/// Selecting by pair membership rather than by response array position,
/// since the test database is shared across every test binary in a
/// `test-db` run and a batch scan sees every active row, not just this
/// test's own two.
fn is_pair(item: &Value, a: &str, b: &str) -> bool {
    let ia = item["place_id_a"].as_str().unwrap_or_default();
    let ib = item["place_id_b"].as_str().unwrap_or_default();
    (ia == a && ib == b) || (ia == b && ib == a)
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test review_queue_score_breakdown -- --ignored"]
async fn deduplicate_persists_and_review_queue_returns_the_score_breakdown() {
    let app = test_router().await;

    // Seed two identical-name places directly through the repository
    // (bypassing `POST /api/places`, whose own real-time duplicate check
    // would reject the second one with 409 before this test ever gets to
    // exercise the batch scan). A unique-per-run name, so the scan finds
    // exactly this pair regardless of what any other test binary already
    // seeded into the shared database — and no shared GLN, so the
    // deterministic short-circuit does not fire and a real weighted
    // per-component breakdown is computed.
    let config = Config::from_env().expect("load config from env");
    let db = create_connection(&config.database)
        .await
        .expect("Postgres connection");
    let repo = place_service::db::PgPlaceRepository::new(db);
    let unique = uuid::Uuid::new_v4();
    let name = format!("Score Breakdown Fixture {unique}");
    let a = Place::new(&name);
    let b = Place::new(&name);
    let stored_a = repo.create(&a).await.expect("seed place A");
    let stored_b = repo.create(&b).await.expect("seed place B");
    let id_a = stored_a.id.to_string();
    let id_b = stored_b.id.to_string();

    // An exact-name pair scores 1.0, so 0.9 still finds it whatever the
    // default matcher threshold. It must not be lower: the stored queue
    // is read below through one page of at most 500, newest first, and
    // at 0.3 this scan paired nearly every short name in the shared
    // database, so this pair fell off the page once other tests seeded
    // a few more places (the review queue cannot yet be paged past 500;
    // spec §13 T-20).
    let (status, body) = post(
        &app,
        "/api/places/deduplicate",
        &json!({ "threshold": 0.9, "max_candidates": 1000 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A record limit below the registry's size is reported, not silent.
    let (_, narrow) = post(
        &app,
        "/api/places/deduplicate",
        &json!({ "threshold": 0.9, "max_candidates": 1 }),
    )
    .await;
    assert_eq!(narrow["places_scanned"], 1, "{narrow}");
    assert_eq!(narrow["all_records_scanned"], false, "{narrow}");
    assert_eq!(narrow["all_pairs_compared"], false, "{narrow}");
    let review_items = body["review_items"].as_array().unwrap();
    let scanned = review_items
        .iter()
        .find(|i| is_pair(i, &id_a, &id_b))
        .unwrap_or_else(|| panic!("expected our seeded pair among the scan results: {body}"));
    let breakdown = &scanned["score_breakdown"];
    assert!(
        !breakdown.is_null(),
        "deduplicate's own response should already carry a breakdown: {body}"
    );
    // Exact-match name ⇒ the name component scores 1.0.
    assert_eq!(breakdown["name_score"], 1.0, "{breakdown}");

    // The stored review queue — a fresh GET, not the scan response —
    // carries the same breakdown, proving it was actually persisted.
    let (status, body) = get(&app, "/api/places/review-queue?limit=500").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().unwrap();
    let stored = items
        .iter()
        .find(|i| is_pair(i, &id_a, &id_b))
        .unwrap_or_else(|| panic!("expected our pair in the stored review queue: {body}"));
    let stored_breakdown = &stored["score_breakdown"];
    assert!(
        !stored_breakdown.is_null(),
        "GET /review-queue's score_breakdown must be non-null: {body}"
    );
    assert_eq!(
        stored_breakdown["name_score"], 1.0,
        "stored breakdown must match the matcher's own component scores: {stored_breakdown}"
    );
}
