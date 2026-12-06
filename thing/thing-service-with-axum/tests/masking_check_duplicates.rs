//! `check-duplicates` / create's `409` candidates honour `?mask_sensitive=`
//! the same way `search` does (spec §13 T-13).
//!
//! Per `agents/share/security.md` invariant 5, a bulk/aggregate read must
//! never reveal more than the equivalent single `GET` would — without
//! this, a caller unable to see a thing's full record via `GET` could
//! still recover it by posting a near-duplicate probe.
//!
//! `#[ignore]`d — run explicitly with
//! `DB_URL=… cargo test --test masking_check_duplicates -- --ignored`.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use thing_service::app::App;
use thing_service::config::Config;
use tower::ServiceExt;

/// Build the real router against the environment-configured database and
/// a temp search index. Same construction `api_integration_test.rs` uses.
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

/// A check-digit-valid ISBN no other test uses: a shared one now makes
/// records duplicates whatever their names (AUD-M16).
fn unique_isbn() -> String {
    let body = format!("978{:09}", uuid::Uuid::new_v4().as_u128() % 10_u128.pow(9));
    let sum: u32 = body
        .chars()
        .zip([1, 3].into_iter().cycle())
        .map(|(digit, weight)| digit.to_digit(10).expect("digit") * weight)
        .sum();
    format!("{body}{}", (10 - sum % 10) % 10)
}

/// A thing with an owner and a globally-unique ISBN identifier, which
/// deterministically short-circuits the matcher to near-1.0 (see
/// `tests/duplicate_detection.rs`), so a probe sharing the ISBN is a
/// reliable duplicate hit regardless of name-index blocking specifics.
fn owned_book(name: &str, isbn: &str) -> Value {
    json!({
        "name": name,
        "owner": "Acme Library Trust",
        "identifiers": [{ "property_id": "Isbn", "value": isbn }],
    })
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test masking_check_duplicates -- --ignored"]
async fn check_duplicates_masks_candidates_when_requested() {
    let app = test_router().await;
    let isbn = unique_isbn();

    let (status, _) = post(
        &app,
        "/api/things",
        &owned_book("Pride and Prejudice", &isbn),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "seed thing should create");

    // Default (no ?mask_sensitive): unmasked, matching search's own default.
    let (status, body) = post(
        &app,
        "/api/things/check-duplicates",
        &owned_book("Pride and Prejudice (duplicate probe)", &isbn),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let candidates = body["candidates"].as_array().expect("candidates");
    assert!(
        !candidates.is_empty(),
        "expected a duplicate hit, got {body}"
    );
    assert_eq!(
        candidates[0]["thing"]["owner"], "Acme Library Trust",
        "unmasked by default: {body}"
    );

    // `?mask_sensitive=true`: the candidate's owner/identifier are
    // redacted the same way `mask_thing`/`/masked` redact them.
    let (status, body) = post(
        &app,
        "/api/things/check-duplicates?mask_sensitive=true",
        &owned_book("Pride and Prejudice (masked probe)", &isbn),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let candidates = body["candidates"].as_array().expect("candidates");
    assert!(
        !candidates.is_empty(),
        "expected a duplicate hit, got {body}"
    );
    let candidate = &candidates[0]["thing"];
    assert_eq!(candidate["owner"], "[owner withheld]", "{body}");
    let identifiers = candidate["identifiers"].as_array().expect("identifiers");
    assert!(
        identifiers[0]["value"]
            .as_str()
            .expect("identifier value")
            .starts_with("****"),
        "identifier value should be masked: {body}"
    );
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test masking_check_duplicates -- --ignored"]
async fn create_409_masks_the_duplicate_candidate_when_requested() {
    let app = test_router().await;
    let isbn = unique_isbn();

    let (status, _) = post(&app, "/api/things", &owned_book("Emma", &isbn)).await;
    assert_eq!(status, StatusCode::CREATED, "seed thing should create");

    // The 409 duplicate body respects the same query flag as create's
    // own request, since the caller posting the create IS the caller
    // who would otherwise recover the hidden record from the 409 body.
    let (status, body) = post(
        &app,
        "/api/things?mask_sensitive=true",
        &owned_book("Emma (duplicate probe)", &isbn),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let details = body["errors"].as_array().expect("errors");
    assert!(
        !details.is_empty(),
        "expected a duplicate candidate, got {body}"
    );
    assert_eq!(details[0]["thing"]["owner"], "[owner withheld]", "{body}");
}
