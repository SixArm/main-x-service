//! After a merge, the survivor is findable by what it gained from the
//! duplicate (`tasks.md` AUD-G9). The merge removed the duplicate from the
//! search index and never re-indexed the survivor.
//!
//! `#[ignore]`d — run with `DB_URL=… cargo test --test merge_search_db -- --ignored`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn app() -> axum::Router {
    let config = place_service::config::Config::from_env().expect("load config from env");
    std::fs::create_dir_all(&config.search.index_path).expect("create search index dir");
    <place_service::app::App as axa_test::TestApp>::boot_test()
        .await
        .expect("boot the app: set DB_URL to a running PostgreSQL")
        .router
        .expect("boot_test builds the router")
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(b) => {
            builder = builder.header("content-type", "application/json");
            Body::from(serde_json::to_vec(b).unwrap())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_merge_survivor_is_found_by_the_duplicates_name() {
    let app = app().await;
    let word = || format!("zq{}", uuid::Uuid::new_v4().simple());
    let (kept_word, gone_word) = (word(), word());
    let mut ids = Vec::new();
    for name in [
        format!("Harbour {kept_word}"),
        format!("Orchard {gone_word}"),
    ] {
        let (status, created) =
            call(&app, "POST", "/api/places", Some(&json!({ "name": name }))).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        ids.push(created["id"].as_str().unwrap().to_string());
    }

    let (status, merged) = call(
        &app,
        "POST",
        "/api/places/merge",
        Some(&json!({ "main_place_id": ids[0], "duplicate_place_id": ids[1] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let (status, found) = call(
        &app,
        "GET",
        &format!("/api/places/search?q={gone_word}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let found = found.to_string();
    assert!(found.contains(&ids[0]), "survivor not found: {found}");
}
