#![warn(clippy::pedantic)]
// `assert!(x.is_empty())` reads better than `assert_eq!(x, [] as [T; 0])`.
#![allow(clippy::assert_is_empty)]

//! Integration tests for the REST API endpoints.
//!
//! These tests build a real [`Router`](axum::Router) via
//! [`common::create_test_router`] (which opens a database connection and
//! search index from the environment config) and drive it with
//! `tower::ServiceExt::oneshot` requests, asserting on status codes and
//! decoded bare JSON bodies. They require a reachable `PostgreSQL`
//! instance (see `docker-compose.test.yml`) and exercise the full
//! create / get / update / delete / search lifecycle plus the
//! not-found path.

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use serde_json::json;
use tower::ServiceExt; // for `oneshot` and `ready`

use person_service::{api::rest::links::LinkView, models::Person};

/// `GET /api/health` returns 200 and identifies the service.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_health_check() {
    let app = common::create_test_router().await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body_str = String::from_utf8(body.to_vec()).unwrap();

    assert!(body_str.contains("healthy"));
    assert!(body_str.contains("person-service"));
}

/// `POST /api/persons` creates a person and assigns a fresh UUID
/// (ignoring the all-zero id in the payload).
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_create_person() {
    let app = common::create_test_router().await;

    let family_name = common::unique_person_name("Create");

    let person_json = json!({
        "id": "00000000-0000-0000-0000-000000000000",
        "name": {
            "use": "official",
            "family": family_name,
            "given": ["Integration", "Test"]
        },
        "birth_date": "1990-05-15",
        "gender": "female"
    });

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&person_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();

    let api_response: Person = serde_json::from_slice(&body).unwrap();

    let person = api_response;
    assert_eq!(person.name.family, family_name);
    assert_eq!(person.name.given, vec!["Integration", "Test"]);
    assert!(person.id.to_string() != "00000000-0000-0000-0000-000000000000");
}

/// Create a person, then `GET /api/persons/{id}` returns the same
/// record.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_create_and_get_person() {
    let app = common::create_test_router().await;

    let family_name = common::unique_person_name("CreateGet");

    // Create person
    let person_json = json!({
        "id": "00000000-0000-0000-0000-000000000000",
        "name": {
            "use": "official",
            "family": family_name,
            "given": ["Get", "Test"]
        },
        "birth_date": "1985-03-20",
        "gender": "male"
    });

    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&person_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(create_response.status(), StatusCode::CREATED);

    let create_body = axum::body::to_bytes(create_response.into_body(), usize::MAX)
        .await
        .unwrap();

    let create_api_response: Person = serde_json::from_slice(&create_body).unwrap();
    let created_person = create_api_response;
    let person_id = created_person.id;

    // Get person by ID
    let get_response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{person_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(get_response.status(), StatusCode::OK);

    let get_body = axum::body::to_bytes(get_response.into_body(), usize::MAX)
        .await
        .unwrap();

    let get_api_response: Person = serde_json::from_slice(&get_body).unwrap();

    let retrieved_person = get_api_response;
    assert_eq!(retrieved_person.id, person_id);
    assert_eq!(retrieved_person.name.family, family_name);
}

/// Create a person, then `PUT /api/persons/{id}` persists a changed
/// given-name list.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_update_person() {
    let app = common::create_test_router().await;

    let family_name = common::unique_person_name("Update");

    // Create person
    let person_json = json!({
        "id": "00000000-0000-0000-0000-000000000000",
        "name": {
            "use": "official",
            "family": family_name,
            "given": ["Update"]
        },
        "birth_date": "1975-11-10",
        "gender": "other"
    });

    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&person_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    let create_body = axum::body::to_bytes(create_response.into_body(), usize::MAX)
        .await
        .unwrap();

    let create_api_response: Person = serde_json::from_slice(&create_body).unwrap();
    let mut person = create_api_response;

    // Update person
    person.name.given = vec!["Update".to_string(), "Modified".to_string()];

    let update_response = app
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/persons/{}", person.id))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&person).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(update_response.status(), StatusCode::OK);

    let update_body = axum::body::to_bytes(update_response.into_body(), usize::MAX)
        .await
        .unwrap();

    let update_api_response: Person = serde_json::from_slice(&update_body).unwrap();
    let updated_person = update_api_response;

    assert_eq!(updated_person.name.given, vec!["Update", "Modified"]);
}

/// Create a person, soft-delete it (204), then confirm a subsequent GET
/// returns 404.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_delete_person() {
    let app = common::create_test_router().await;

    let family_name = common::unique_person_name("Delete");

    // Create person
    let person_json = json!({
        "id": "00000000-0000-0000-0000-000000000000",
        "name": {
            "use": "official",
            "family": family_name,
            "given": ["Delete"]
        },
        "birth_date": "1988-07-25",
        "gender": "unknown"
    });

    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&person_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    let create_body = axum::body::to_bytes(create_response.into_body(), usize::MAX)
        .await
        .unwrap();

    let create_api_response: Person = serde_json::from_slice(&create_body).unwrap();
    let person = create_api_response;

    // Delete person
    let delete_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/persons/{}", person.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(delete_response.status(), StatusCode::NO_CONTENT);

    // Try to get deleted person - should return None (or 404 depending on implementation)
    let get_response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{}", person.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    // Soft delete means person is not returned
    assert_eq!(get_response.status(), StatusCode::NOT_FOUND);
}

/// Create a person, then `GET /api/persons/search` finds it by family
/// name (after a brief indexing delay).
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_search_persons() {
    let app = common::create_test_router().await;

    let family_name = common::unique_person_name("Search");

    // Create a person to search for
    let person_json = json!({
        "id": "00000000-0000-0000-0000-000000000000",
        "name": {
            "use": "official",
            "family": family_name,
            "given": ["Searchable"]
        },
        "birth_date": "1992-04-18",
        "gender": "female"
    });

    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&person_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(create_response.status(), StatusCode::CREATED);

    // Give search engine time to index (in production this would be async)
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    // Search for the person
    let search_response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/search?q={family_name}&limit=10"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(search_response.status(), StatusCode::OK);

    let search_body = axum::body::to_bytes(search_response.into_body(), usize::MAX)
        .await
        .unwrap();

    let body_str = String::from_utf8(search_body.to_vec()).unwrap();

    // Should contain the search term
    assert!(body_str.contains(&family_name));
}

/// `GET /api/persons` is a genuine database-backed "list everything"
/// endpoint — distinct from `/persons/search`, and added specifically
/// because `/persons/search?q=*` is **not** a reliable way to enumerate a
/// collection (a live investigation found the Tantivy index can carry
/// stale entries the database no longer has, so a small-`limit` `q=*`
/// page can come back empty even though matching rows exist; see this
/// endpoint's `CHANGELOG.md` entry). This test creates several people
/// with a unique marker family name and pages through the **entire**
/// collection with a `limit` smaller than the created count, proving:
/// (a) every created person is found somewhere across the pages (no
/// silent loss — the bug this endpoint replaces), and (b) no created
/// person is seen twice across pages (deterministic `ORDER BY id`
/// pagination, not an unordered `LIMIT`/`OFFSET` that could duplicate
/// rows across pages under concurrent writes).
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_list_persons_paginates_every_created_record_exactly_once() {
    let app = common::create_test_router().await;

    // Genuinely distinct surnames, not just distinct suffixes: a shared
    // long prefix (e.g. the same `TestPersonListPaginate` base with only
    // a trailing digit/timestamp differing) scores high enough under
    // Jaro-Winkler that real-time duplicate detection legitimately 409s
    // on create — a false failure unrelated to what this test proves. A
    // timestamp suffix shared across all seven still keeps this run's
    // rows distinct from a previous run's leftover rows in the same
    // database.
    let run_suffix = chrono::Utc::now().timestamp_micros();
    let surnames = [
        "Abernathy",
        "Blackwood",
        "Cavendish",
        "Dunmore",
        "Ellsworth",
        "Fitzgerald",
        "Greenhalgh",
    ];
    let created_count = surnames.len();
    let mut created_ids = std::collections::HashSet::new();

    for (i, surname) in surnames.iter().enumerate() {
        let family_name = format!("{surname}{run_suffix}");
        let person_json = json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "name": { "family": family_name, "given": [format!("Page{i}")] },
            "gender": "unknown",
        });
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/persons")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&person_json).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created: Person = serde_json::from_slice(&body).unwrap();
        created_ids.insert(created.id);
    }
    assert_eq!(created_ids.len(), created_count, "each POST made a new id");

    // Page through the WHOLE collection by following signed cursors in
    // `Link: rel="next"` (agents/share/restful.md).
    let page_limit = 3usize;
    let mut seen_ids: Vec<uuid::Uuid> = Vec::new();
    let mut pages = 0usize;
    let mut next = Some(format!("/api/persons?limit={page_limit}"));
    while let Some(uri) = next.take() {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        next = response
            .headers()
            .get(axum::http::header::LINK)
            .and_then(|v| v.to_str().ok())
            .and_then(|link| link.strip_prefix('<').and_then(|l| l.split_once('>')))
            .map(|(target, _)| target.to_owned());
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let page: person_service::api::rest::handlers::ListResponse =
            serde_json::from_slice(&body).unwrap();
        assert!(page.persons.len() <= page_limit);
        for p in page.persons {
            seen_ids.push(p.id);
        }
        pages += 1;
        assert!(pages < 10_000, "paginated far past any plausible total");
    }
    assert!(
        pages >= 2,
        "created {created_count} persons at limit {page_limit}"
    );

    // No duplicate across pages (dedup would hide a would-be duplicate).
    let seen_unique: std::collections::HashSet<_> = seen_ids.iter().copied().collect();
    assert_eq!(
        seen_ids.len(),
        seen_unique.len(),
        "a record was returned on more than one page — pagination is not stable"
    );

    // Every person we created is present somewhere in the full walk.
    for id in &created_ids {
        assert!(
            seen_unique.contains(id),
            "created person {id} was never seen while paginating /api/persons"
        );
    }
}

/// CUR-1: `GET /api/persons` refuses `limit=0`, `limit > 500`, and an unsigned
/// or forged cursor with `422 invalid_page`.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_list_persons_rejects_invalid_limit_or_forged_cursor() {
    let app = common::create_test_router().await;

    for uri in [
        "/api/persons?limit=0",
        "/api/persons?limit=501",
        "/api/persons?cursor=AAAA",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
    }
}

/// CUR-1: `GET /api/persons/search` refuses `limit=0`, `limit > 500`, and an
/// unsigned or forged cursor with `422 invalid_page` before querying the index.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_search_rejects_invalid_limit_or_forged_cursor() {
    let app = common::create_test_router().await;

    for uri in [
        "/api/persons/search?q=anything&limit=0",
        "/api/persons/search?q=anything&limit=501",
        "/api/persons/search?q=anything&cursor=AAAA",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            problem["code"], "invalid_page",
            "expected the invalid_page problem for {uri}, got: {problem}"
        );
    }
}

/// A body that does not fit is a problem that says what was wrong, through
/// `axa::extract::Json`, and quotes nothing the caller sent. Axum's own
/// extractor answered with a bare status.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_a_malformed_body_is_a_problem_saying_what_was_wrong() {
    let app = common::create_test_router().await;

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"name": "a-secret-value-42"}"#))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(problem["code"], "unprocessable_entity", "{problem}");
    let detail = problem["detail"]
        .as_str()
        .expect("the problem says what was wrong");
    assert!(!detail.is_empty());
    assert!(
        !detail.contains("a-secret-value-42"),
        "the detail quotes the request: {detail}"
    );
}

/// `GET /api/persons/{id}` for an unknown id returns 404.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_get_person_not_found() {
    let app = common::create_test_router().await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/persons/00000000-0000-0000-0000-000000000001")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// SEC-B5: `POST /api/persons/merge` with `main == duplicate` is rejected
/// with `422` — merging a record into itself would apply the survivor and
/// then soft-delete the same id, destroying the record. The guard runs
/// before any fetch, so no rows need to exist.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_merge_into_self_is_rejected() {
    let app = common::create_test_router().await;

    let same = "11111111-1111-1111-1111-111111111111";
    let merge_json = json!({
        "main_person_id": same,
        "duplicate_person_id": same,
        "merge_reason": "self-merge guard test"
    });

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons/merge")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&merge_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body_str = String::from_utf8(body.to_vec()).unwrap();
    assert!(
        body_str.contains("invalid_merge") || body_str.contains("must differ"),
        "expected the self-merge rejection reason, got: {body_str}"
    );
}

/// Create a minimal person via the real `POST /api/persons` handler
/// (not the model layer directly), so the round trip below also covers
/// the create → search-index → merge path an operator actually drives.
async fn create_minimal_person(
    app: &axum::Router,
    family: &str,
    given: &str,
    birth_date: &str,
) -> Person {
    let body = json!({
        "name": { "family": family, "given": [given] },
        "birth_date": birth_date,
        "gender": "female"
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let api: Person = serde_json::from_slice(&bytes).unwrap();
    api
}

/// Merging two *different* real persons round-trips the `"old"`-aliased
/// name and the `Replaces` link through Postgres.
///
/// Regression test for a bug TUT-2's live verification found: `merge`
/// always sets the duplicate's primary name to `NameUse::Old` and always
/// adds a `LinkType::Replaces` link, and the repository wrote both via
/// `format!("{:?}")` (`"Old"`, `"Replaces"`) into columns whose CHECK
/// constraints accept only lowercase — so **every** merge of two
/// different persons failed with a `500 DATABASE_ERROR`, unconditionally.
/// `test_merge_into_self_is_rejected` above never reached the insert (it
/// exits on the equal-id guard), so this was the only merge path in the
/// suite that would have caught it. This test both merges and then
/// re-fetches the survivor, so it pins the write side (the insert
/// succeeding at all) and the read side (the stored lowercase tags
/// deserializing back to the right enum variants) together.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_merge_two_persons_round_trips_alias_name_and_replaces_link() {
    let app = common::create_test_router().await;

    let main_family = common::unique_person_name("MergeMain");
    let dup_family = common::unique_person_name("MergeDup");
    // Different birth years so the second create's own duplicate-detection
    // blocking query (family-name fuzzy + exact birth year) can't find the
    // first — this test is about merge, not duplicate detection, and a
    // same-year 409 here would be a self-inflicted false positive rather
    // than a finding about the code under test.
    let main = create_minimal_person(&app, &main_family, "Main", "1990-01-01").await;
    let duplicate = create_minimal_person(&app, &dup_family, "Dup", "1955-06-15").await;

    let merge_json = json!({
        "main_person_id": main.id,
        "duplicate_person_id": duplicate.id,
        "merge_reason": "regression test"
    });
    let merge_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons/merge")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&merge_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    let merge_body = axum::body::to_bytes(merge_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let merged: serde_json::Value = serde_json::from_slice(&merge_body).unwrap();
    assert_eq!(
        merged["merge_record"]["status"], "completed",
        "expected a successful merge, got: {merged}"
    );

    // Re-fetch the survivor: proves the alias name and link were not only
    // accepted but actually persisted and read back correctly.
    let get_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{}", main.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let get_body = axum::body::to_bytes(get_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let get_api_response: Person = serde_json::from_slice(&get_body).unwrap();
    let survivor = get_api_response;

    let alias = survivor
        .additional_names
        .iter()
        .find(|n| n.family == dup_family)
        .expect("duplicate's primary name should survive as an additional_names alias");
    assert_eq!(alias.use_type, Some(person_service::models::NameUse::Old));

    let link = survivor
        .links
        .iter()
        .find(|l| l.other_person_id == duplicate.id)
        .expect("survivor should carry a link to the merged-away duplicate");
    assert_eq!(link.link_type, person_service::models::LinkType::Replaces);

    // And the duplicate itself is soft-deleted, not merely relinked.
    let dup_get_response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{}", duplicate.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        dup_get_response.status(),
        StatusCode::NOT_FOUND,
        "a merged-away duplicate should answer 404, same as any other soft-deleted record"
    );
}

/// A `LinkType::ReplacedBy` link round-trips through Postgres.
///
/// Regression test for PRO-P2: `LinkType`'s `#[serde(rename_all =
/// "lowercase")]` alone serializes `ReplacedBy` as `"replacedby"`, but
/// the `person_links.link_type` CHECK constraint (2024-12-28 migration)
/// only accepts `'replaced_by'` — every other variant (`Replaces`,
/// `Refer`, `Seealso`) is a single lowercase word so the mismatch was
/// specific to this one variant, and nothing in the merge path (which
/// only ever writes `Replaces`, see the round-trip test above) exercised
/// it. This test writes a `ReplacedBy` link directly via `PUT` and
/// re-fetches, pinning both the write (the `#[serde(rename =
/// "replaced_by")]` override satisfying the CHECK constraint) and the
/// read (the stored `'replaced_by'` tag deserializing back to
/// `LinkType::ReplacedBy`).
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_replaced_by_link_round_trips() {
    use person_service::models::{LinkType, PersonLink};

    let app = common::create_test_router().await;

    let family_a = common::unique_person_name("ReplacedByA");
    let family_b = common::unique_person_name("ReplacedByB");
    let person_a = create_minimal_person(&app, &family_a, "A", "1980-02-02").await;
    let person_b = create_minimal_person(&app, &family_b, "B", "1981-03-03").await;

    let mut updated = person_a.clone();
    updated.links.push(PersonLink {
        other_person_id: person_b.id,
        link_type: LinkType::ReplacedBy,
    });

    let update_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/persons/{}", person_a.id))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&updated).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let update_status = update_response.status();
    let update_body = axum::body::to_bytes(update_response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        update_status,
        StatusCode::OK,
        "expected the ReplacedBy link to satisfy the CHECK constraint, got: {}",
        String::from_utf8_lossy(&update_body)
    );

    let get_response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{}", person_a.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let get_body = axum::body::to_bytes(get_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let get_api_response: Person = serde_json::from_slice(&get_body).unwrap();
    let survivor = get_api_response;

    let link = survivor
        .links
        .iter()
        .find(|l| l.other_person_id == person_b.id)
        .expect("the ReplacedBy link should round-trip");
    assert_eq!(link.link_type, LinkType::ReplacedBy);
}

/// A person carrying `telecom` (with `use_type` set) and an identifier
/// with `use_type` set round-trips through Postgres.
///
/// The other half of the PERSON-CONTACT-CASE fix (`tasks.md`): before
/// it, **any** person carrying `telecom` failed to create at all —
/// `examples/data/README.md` documents this as the reason
/// `examples/data/persons.jsonl` carries no top-level `telecom` and no
/// name/identifier `use_type`. This pins the fix directly rather than
/// only via the merge path above (which exercises `NameUse`/`LinkType`
/// but not `ContactPointSystem`/`ContactPointUse`/`IdentifierUse`).
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_create_person_with_telecom_and_identifier_use_type_round_trips() {
    use person_service::models::{ContactPointSystem, ContactPointUse, IdentifierUse};

    let app = common::create_test_router().await;

    let family = common::unique_person_name("Telecom");
    let body = json!({
        "name": { "family": family, "given": ["Contact"] },
        "birth_date": "1992-02-02",
        "gender": "other",
        // `use_type`, not `use` — the wire field carries no serde rename,
        // and several *other* tests in this file (and
        // `examples/api/person.http`) write `"use"` here, which silently
        // no-ops rather than erroring (`#[serde(default)]`). Using the
        // real field name here is deliberate: this test exists to prove
        // `use_type` round-trips, so it has to actually set it.
        "telecom": [
            { "system": "phone", "value": "+1 555 0100", "use_type": "mobile" },
            { "system": "email", "value": "contact@example.org" }
        ],
        "identifiers": [
            { "identifier_type": "MRN", "system": "urn:test:mrn", "value": "MRN-1", "use_type": "official" }
        ]
    });

    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = create_response.status();
    let create_body = axum::body::to_bytes(create_response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::CREATED,
        "expected 201, got {status}: {}",
        String::from_utf8_lossy(&create_body)
    );
    let created: Person = serde_json::from_slice(&create_body).unwrap();
    let person_id = created.id;

    let get_response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{person_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let get_body = axum::body::to_bytes(get_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let retrieved = serde_json::from_slice::<Person>(&get_body).unwrap();

    let phone = retrieved
        .telecom
        .iter()
        .find(|cp| cp.system == ContactPointSystem::Phone)
        .expect("phone telecom entry should round-trip");
    assert_eq!(phone.use_type, Some(ContactPointUse::Mobile));

    let email = retrieved
        .telecom
        .iter()
        .find(|cp| cp.system == ContactPointSystem::Email)
        .expect("email telecom entry should round-trip");
    assert_eq!(email.use_type, None);

    let identifier = retrieved
        .identifiers
        .first()
        .expect("identifier should round-trip");
    assert_eq!(identifier.use_type, Some(IdentifierUse::Official));
}

/// `GET /api/persons/{id}/audit/disclosures` answers the HIPAA
/// §164.528 accounting question, and — critically — says whether it can
/// answer it at all.
///
/// The caveat is the load-bearing assertion. `PERSON_AUDIT_READS`
/// defaults off across the family, so an empty accounting means "reads
/// are not being recorded", not "this record was never disclosed". An
/// endpoint that returned `[]` without saying so would give a false
/// answer to a question a data subject is legally entitled to have
/// answered truthfully.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_disclosure_accounting_states_whether_it_is_complete() {
    let app = common::create_test_router().await;

    let payload = json!({
        // A UUID rather than the shared timestamped helper: that helper
        // produces names sharing a long prefix across runs, which the
        // matcher scores as a duplicate and rejects with `409`.
        "name": {
            "family": format!("Acct{}", uuid::Uuid::new_v4().simple()),
            "given": ["Disclosure"]
        },
        "gender": "unknown"
    });
    let created = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(created.into_body(), usize::MAX)
        .await
        .unwrap();
    let created: Person = serde_json::from_slice(&body).unwrap();
    let id = created.id;

    // Perform an actual disclosing read: naming a recipient is what makes
    // an access a §164.528 *disclosure* rather than an internal access, so
    // without this the accounting would be trivially empty and the test
    // would pin nothing.
    let read = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{id}"))
                .header("x-purpose-of-use", "treatment")
                .header("x-disclosure-recipient", "referring-clinic")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(read.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{id}/audit/disclosures"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let report = parsed;

    assert_eq!(report["id"].as_str().unwrap(), id.to_string());
    assert!(report["disclosures"].is_array());
    assert_eq!(
        report["count"].as_u64().unwrap(),
        report["disclosures"].as_array().unwrap().len() as u64
    );

    let enabled = report["read_auditing_enabled"].as_bool().unwrap();
    let caveat = report["caveat"].as_str().unwrap();
    if enabled {
        assert!(caveat.contains("complete"), "caveat: {caveat}");
        // With auditing on, the disclosing read above must appear, and it
        // must carry what §164.528 asks for: to whom, and why.
        let first = &report["disclosures"][0];
        assert!(first["disclosure"].as_bool().unwrap());
        assert_eq!(
            first["context"]["recipient"].as_str().unwrap(),
            "referring-clinic"
        );
        assert_eq!(
            first["context"]["purpose_of_use"].as_str().unwrap(),
            "treatment"
        );
    } else {
        assert!(
            caveat.contains("INCOMPLETE") && caveat.contains("PERSON_AUDIT_READS"),
            "an accounting that cannot see reads must say so, and name the switch: {caveat}"
        );
    }
}

/// The accounting of an unknown record is empty, as its audit trail is: the
/// same answer as for a stored record never disclosed, so it does not tell a
/// prober which ids exist. With `PERSON_REQUIRE_AUTH` on, an unknown id
/// also needs the `destructive` permission (UPD-6).
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_disclosure_accounting_for_unknown_record_is_empty() {
    let app = common::create_test_router().await;
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/persons/{}/audit/disclosures",
                    uuid::Uuid::new_v4()
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["count"], 0);
}

/// GDPR Art. 17 erasure destroys the personal data across every table
/// that holds it, and the tamper-evident hash chain still verifies.
///
/// The chain assertion is the load-bearing one. Erasure is implemented as
/// redaction rather than deletion precisely so that Art. 17 and HIPAA
/// §164.312(c) can both be satisfied: deleting the audit rows would
/// honour one and destroy the other. If this ever fails, the two
/// obligations have stopped being simultaneously satisfiable and the
/// design is broken — not the test.
///
/// The child-table assertions matter because a person is relational.
/// Unlike care-pathway and case, where the whole payload is one JSONB
/// column, a person's identifiers, addresses, and contacts live in
/// separate tables — so an erasure that only touched the parent row would
/// look successful while leaving the actual personal data in place. The
/// test therefore checks the data is gone through the API rather than
/// trusting the reported counts.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_erasure_destroys_personal_data_and_the_chain_still_verifies() {
    let app = common::create_test_router().await;

    let payload = json!({
        "name": {
            "family": format!("Erase{}", uuid::Uuid::new_v4().simple()),
            "given": ["Right", "ToBeForgotten"]
        },
        "gender": "female",
        "birth_date": "1985-03-02",
        "tax_id": "AB123456C",
        "identifiers": [{
            "identifier_type": "SSN",
            "system": "http://hl7.org/fhir/sid/us-ssn",
            "value": format!("SSN-{}", uuid::Uuid::new_v4())
        }],
        "addresses": [{
            "line1": "12 Erasure Way",
            "city": "Leeds",
            "postal_code": "LS1 1AA",
            "country": "GB"
        }]
    });
    let created = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(created.into_body(), usize::MAX)
        .await
        .unwrap();
    let created: Person = serde_json::from_slice(&body).unwrap();
    let person = created;
    let id = person.id;
    assert!(
        !person.identifiers.is_empty(),
        "fixture must have data to erase"
    );
    assert!(!person.addresses.is_empty());

    let erased = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/persons/{id}/erase"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(erased.status(), StatusCode::OK);
    let body = axum::body::to_bytes(erased.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let outcome = parsed;
    assert!(outcome["irreversible"].as_bool().unwrap());
    assert!(outcome["payload_erased"].as_bool().unwrap());
    assert!(
        outcome["child_rows_deleted"].as_u64().unwrap() >= 3,
        "at least the name, identifier, and address rows: {outcome}"
    );
    assert!(
        outcome["audit_rows_redacted"].as_u64().unwrap() >= 1,
        "the create above left audit content to redact: {outcome}"
    );

    assert_person_data_destroyed(id).await;

    assert_chain_verifies_with_redactions(app).await;
}

/// The chain still verifies across the redacted rows, and the redactions
/// are counted rather than hidden.
///
/// Split out of the test above so each stays under the line limit, and
/// because this is the single assertion the whole redaction design exists
/// to make true.
async fn assert_chain_verifies_with_redactions(app: axum::Router) {
    let verify = app
        .oneshot(
            Request::builder()
                .uri("/api/audit/verify?limit=1000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(verify.status(), StatusCode::OK);
    let body = axum::body::to_bytes(verify.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let report = parsed;
    assert!(
        report["verified"].as_bool().unwrap(),
        "redaction must preserve linkage: {report}"
    );
    assert!(
        report["redacted"].as_u64().unwrap() >= 1,
        "the redacted rows must be counted, not hidden: {report}"
    );
}

/// Erasing an unknown id is a valid request, not a `404`.
///
/// A `404` would confirm to a prober which ids are unknown, and a
/// subject's right to erasure does not lapse merely because no live
/// record remains — audit content held about the id is still personal
/// data.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_erasure_of_an_unknown_id_is_answered_not_refused() {
    let app = common::create_test_router().await;
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/persons/{}/erase", uuid::Uuid::new_v4()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let outcome = parsed;
    assert!(!outcome["payload_erased"].as_bool().unwrap());
    assert!(outcome["irreversible"].as_bool().unwrap());
}

/// Ground truth for a person erasure, in SQL rather than through the API.
///
/// Erasure soft-deletes the record, so a subsequent `GET` may return
/// `404` — and an assertion guarded by "if the read succeeded" would then
/// pass without checking anything at all. A `404` proves the record is
/// unreachable, not that the data is gone, and "unreachable" is exactly
/// the weaker claim erasure is not allowed to settle for.
async fn assert_person_data_destroyed(id: uuid::Uuid) {
    let conn = common::db().await;

    for (sql, label) in [
        (
            "SELECT count(*) AS n FROM person_identifiers WHERE person_id = $1",
            "identifiers",
        ),
        (
            "SELECT count(*) AS n FROM person_addresses WHERE person_id = $1",
            "addresses",
        ),
        (
            "SELECT count(*) AS n FROM person_contacts WHERE person_id = $1",
            "contacts",
        ),
        (
            "SELECT count(*) AS n FROM person_documents WHERE person_id = $1",
            "documents",
        ),
        (
            "SELECT count(*) AS n FROM person_photos WHERE person_id = $1",
            "photos",
        ),
    ] {
        assert_eq!(
            common::count_rows(&conn, sql, id).await,
            0,
            "{label} survived erasure"
        );
    }

    // Exactly one name row remains, and it is the tombstone: read paths
    // assume a person has at least one name, so leaving none would make an
    // erased record a landmine rather than a clean degradation.
    assert_eq!(
        common::count_rows(
            &conn,
            "SELECT count(*) AS n FROM person_names \
             WHERE person_id = $1 AND family = '(erased)' AND is_primary",
            id
        )
        .await,
        1,
        "the tombstone name must be present, and primary (PE-E3)"
    );
    assert_eq!(
        common::count_rows(
            &conn,
            "SELECT count(*) AS n FROM person_names WHERE person_id = $1",
            id
        )
        .await,
        1,
        "a real name survived alongside the tombstone"
    );

    // The parent row itself is scrubbed and retired.
    assert_eq!(
        common::count_rows(
            &conn,
            "SELECT count(*) AS n FROM persons WHERE id = $1 \
             AND tax_id IS NULL AND birth_date IS NULL AND gender = 'unknown' \
             AND active = FALSE AND deleted_at IS NOT NULL",
            id
        )
        .await,
        1,
        "the persons row was not fully scrubbed and retired"
    );
}

/// After `m20260726_000003_drop_audit_triggers`, **no writer produces an
/// unchained audit row**: a full create/update/delete cycle leaves every
/// row carrying a chain digest.
///
/// This is the pin for the trigger removal. The
/// `audit_patients_changes` / `audit_organizations_changes` triggers
/// wrote into `audit_log` from the database, where the application's
/// hashing and advisory lock are unreachable, so their rows landed with a
/// NULL `hash`. Verification skipped them, which meant an inserted row
/// with a NULL `hash` did not register as a break and a trigger row could
/// be deleted without breaking linkage either — roughly half the trail
/// was a log rather than evidence.
///
/// Asserted on a **fresh** database, which is what CI provides: rows
/// written before the migration keep their NULL `hash` deliberately
/// (deleting them would destroy history, and they carry no digest to
/// invalidate), so this assertion is about writers, not about history.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_no_writer_produces_unchained_audit_rows() {
    let app = common::create_test_router().await;

    let payload = json!({
        "name": {
            "family": format!("Chained{}", uuid::Uuid::new_v4().simple()),
            "given": ["No", "Triggers"]
        },
        "gender": "unknown"
    });
    let created = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(created.into_body(), usize::MAX)
        .await
        .unwrap();
    let created: Person = serde_json::from_slice(&body).unwrap();
    let id = created.id;

    // A delete exercises the third trigger branch (`TG_OP = 'DELETE'`,
    // which a soft delete reached as an UPDATE).
    let deleted = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/persons/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(deleted.status().is_success() || deleted.status() == StatusCode::NO_CONTENT);

    // Ground truth: no row anywhere in the trail lacks a digest.
    let conn = common::db().await;
    let unchained = common::count_rows(
        &conn,
        "SELECT count(*) AS n FROM audit_log WHERE hash IS NULL AND $1 IS NOT NULL",
        id,
    )
    .await;
    assert_eq!(
        unchained, 0,
        "a writer is still appending unchained audit rows; \
     the database triggers should have been dropped"
    );

    // And the trigger's own entity_type must be absent: nothing writes it.
    let legacy = common::count_rows(
        &conn,
        "SELECT count(*) AS n FROM audit_log WHERE entity_type = 'patient' \
     AND $1 IS NOT NULL",
        id,
    )
    .await;
    assert_eq!(legacy, 0, "the dropped trigger is still writing rows");
}

/// The per-entity audit endpoint returns the record's rows, including the
/// **read** rows the disclosure path writes.
///
/// Before 2026-07-26 the two writers disagreed on `entity_type` — mutations
/// wrote `"Person"`, read-auditing wrote `"person"` — and this endpoint
/// filtered on one spelling, so it silently omitted every read. A short
/// audit answer is worse than an error: nothing in the response says it is
/// incomplete.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_entity_audit_covers_every_entity_type_spelling() {
    let app = common::create_test_router().await;

    let payload = json!({
        "name": {
            "family": format!("Spelling{}", uuid::Uuid::new_v4().simple()),
            "given": ["Audit"]
        },
        "gender": "unknown"
    });
    let created = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(created.into_body(), usize::MAX)
        .await
        .unwrap();
    let created: Person = serde_json::from_slice(&body).unwrap();
    let id = created.id;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{id}/audit"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    let rows = parsed;
    assert!(
        !rows.is_empty(),
        "the create must appear in this record's audit history"
    );

    // Whatever spelling a row carries, the endpoint must have returned it:
    // compare against the database rather than trusting the filter.
    let conn = common::db().await;
    let total = common::count_rows(
        &conn,
        "SELECT count(*) AS n FROM audit_log WHERE entity_id = $1",
        id,
    )
    .await;
    assert_eq!(
        i64::try_from(rows.len()).expect("row count fits in i64"),
        total,
        "the endpoint returned {} of {total} audit rows for this record — \
     a spelling is being filtered out",
        rows.len()
    );
}

/// Row-level record integrity: **every** write path leaves the record's
/// content hash matching its content.
///
/// This is the test the feature lives or dies by. The hash is only useful
/// if a mismatch means tampering — so a write path that forgets to rehash
/// produces a false accusation, which is worse than having no control at
/// all. The compiler catches only one of the four paths (`create`, whose
/// initializer names every column); `update`, `merge`, and `delete` build
/// their `ActiveModel` with `..Default::default()` and compile happily
/// while silently leaving a stale digest. So each is exercised here.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_every_write_path_rehashes_the_record() {
    let app = common::create_test_router().await;

    let create = |suffix: &str| {
        json!({
            "name": {
                "family": format!("Integ{}{}", suffix, uuid::Uuid::new_v4().simple()),
                "given": ["Hash"]
            },
            "gender": "female",
            "tax_id": "AB123456C"
        })
    };

    // 1. create
    let id = create_person(&app, &create("Create")).await;
    assert_records_verify(&app, "after create").await;

    // 2. update
    let mut updated = create("Update");
    updated["id"] = json!(id);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/persons/{id}"))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&updated).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        response.status().is_success(),
        "update failed: {:?}",
        response.status()
    );
    assert_records_verify(&app, "after update").await;

    // 3. delete (soft) — changes the lifecycle state the digest binds
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/persons/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.status().is_success() || response.status() == StatusCode::NO_CONTENT);
    assert_records_verify(&app, "after soft delete").await;

    // 4. erase — clears the hash rather than recomputing one over a
    //    half-destroyed record, so it must report as a gap, never a
    //    mismatch.
    let erased = create_person(&app, &create("Erase")).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/persons/{erased}/erase"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_records_verify(&app, "after erasure").await;
}

/// An out-of-band SQL edit to a **child table** is detected.
///
/// This is the gap the dropped database triggers never closed. The edit
/// writes no audit row, so the audit chain still verifies — and it touches
/// `person_identifiers`, not `persons`, so a digest over the parent row
/// alone would not have noticed either.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_out_of_band_sql_edit_to_a_child_table_is_detected() {
    let app = common::create_test_router().await;
    let payload = json!({
        "name": {
            "family": format!("Tamper{}", uuid::Uuid::new_v4().simple()),
            "given": ["Detect"]
        },
        "gender": "male",
        "identifiers": [{
            "identifier_type": "SSN",
            "system": "http://hl7.org/fhir/sid/us-ssn",
            "value": format!("SSN-{}", uuid::Uuid::new_v4())
        }]
    });
    let id = create_person(&app, &payload).await;
    assert_records_verify(&app, "before tampering").await;

    // Edit the stored identifier directly, writing no audit row.
    let conn = common::db().await;
    sqlx::query("UPDATE person_identifiers SET value = 'TAMPERED' WHERE person_id = $1")
        .bind(id)
        .execute(&conn)
        .await
        .expect("tamper");

    // The audit chain is untouched — that is the point.
    let verify = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/audit/verify?limit=1000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(verify.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        parsed["verified"].as_bool().unwrap(),
        "the audit chain cannot see a record edit — that is why this control exists"
    );

    // Record integrity does see it, and names the record.
    let report = record_integrity_report(&app).await;
    assert!(
        !report["verified"].as_bool().unwrap(),
        "an out-of-band child-table edit must be detected: {report}"
    );
    let flagged: Vec<&str> = report["mismatched"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(
        flagged.contains(&id.to_string().as_str()),
        "the tampered record must be named: {report}"
    );

    // Leave no deliberately-corrupted record behind: the database is
    // shared with every other DB-gated target in this crate.
    common::purge_record(&conn, id).await;
}

/// Create a person through the API and return its id.
async fn create_person(app: &axum::Router, payload: &serde_json::Value) -> uuid::Uuid {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: Person = serde_json::from_slice(&body).unwrap();
    parsed.id
}

/// Fetch the record-integrity report.
async fn record_integrity_report(app: &axum::Router) -> serde_json::Value {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/records/verify?limit=500")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    parsed
}

/// Assert no record reports as tampered.
async fn assert_records_verify(app: &axum::Router, stage: &str) {
    let report = record_integrity_report(app).await;
    assert!(
        report["verified"].as_bool().unwrap(),
        "{stage}: a write path did not rehash its record — \
         this is a false tamper report, not a real one: {report}"
    );
    // Guard against passing vacuously: if nothing were ever hashed, every
    // record would count as `unhashed` and `verified` would still be true,
    // so the assertion above would hold while the feature did nothing.
    assert!(
        report["intact"].as_u64().unwrap() >= 1,
        "{stage}: no record carries a verified hash, so this proves nothing: {report}"
    );
}

/// **The external witness.** Deleting audit rows wholesale is invisible
/// to the chain — remove the tail and no successor is left to break, so
/// the shortened chain verifies perfectly. A checkpoint recorded off-box
/// is what catches it.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn test_a_recorded_checkpoint_detects_wholesale_deletion() {
    let app = common::create_test_router().await;
    create_person(
        &app,
        &json!({
            "name": {
                "family": format!("Witness{}", uuid::Uuid::new_v4().simple()),
                "given": ["Checkpoint"]
            },
            "gender": "unknown"
        }),
    )
    .await;

    let taken = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/audit/checkpoint")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(taken.status(), StatusCode::OK);
    let body = axum::body::to_bytes(taken.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let checkpoint = parsed;

    // Delete the trail as an attacker with SQL access would. No audit row
    // is written; nothing in-band records it.
    let conn = common::db().await;
    sqlx::query("DELETE FROM audit_log")
        .execute(&conn)
        .await
        .expect("delete the trail");

    // The chain's own verification is perfectly happy — the blind spot.
    let chain = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/audit/verify?limit=1000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(chain.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        parsed["verified"].as_bool().unwrap(),
        "an emptied chain verifies vacuously — which is why the witness exists"
    );

    // The checkpoint is not fooled.
    let checked = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/audit/checkpoint/verify")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&checkpoint).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(checked.status(), StatusCode::OK);
    let body = axum::body::to_bytes(checked.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let report = parsed;
    assert_eq!(
        report["honoured"], false,
        "wholesale deletion must be detected: {report}"
    );
    assert_eq!(
        report["verdict"]["verdict"], "anchor_missing",
        "and named as a deletion, not a content change: {report}"
    );
}

/// `GET /api/compliance` is mounted and reports build provenance.
///
/// Mounted, not merely compiled: the family has shipped a FHIR module
/// whose handlers existed but whose routes were never wired, so a route
/// test earns its keep.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_compliance_identification_is_mounted() {
    let app = common::create_test_router().await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/compliance")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body_str = String::from_utf8(body.to_vec()).unwrap();

    assert!(body_str.contains("person-service"));
    // The absent medical-device classification is stated, not implied.
    assert!(body_str.contains("IEC 62304"));
    // NWS-H1: the residency declaration is readable off the running
    // service; with nothing set it says so rather than implying a region.
    let json: serde_json::Value = serde_json::from_str(&body_str).unwrap();
    assert!(json["data_protection"]["residency"].is_string());
    assert!(json["data_protection"]["art9_condition"].is_string());
}

/// `GET /api/compliance/sbom` names every dependency's exact version, so
/// it needs a verified caller even with `PERSON_REQUIRE_AUTH` off. The
/// document itself is checked in `tests/enforcement.rs`, which has a token.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_compliance_sbom_needs_a_caller_with_enforcement_off() {
    let app = common::create_test_router().await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/compliance/sbom")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// The cross-service link endpoints (`api/rest/links.rs`) answer bare JSON,
/// like every other person REST endpoint (`spec/restful` §1.3): a created
/// link is the `LinkView`, a list is the array, and a withdrawal is `{}`.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test api_integration_test -- --ignored`"]
async fn test_links_endpoints_answer_bare_json() {
    let app = common::create_test_router().await;

    let family_name = common::unique_person_name("Links");
    let person_json = json!({
        "id": "00000000-0000-0000-0000-000000000000",
        "name": { "family": family_name, "given": ["Envelope", "Test"] },
        "gender": "female"
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/persons")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&person_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let created: Person = serde_json::from_slice(&body).unwrap();
    let person_id = created.id;

    // Create a same_identity link — the response is the link itself.
    let to_ref = format!("worker:{}", uuid::Uuid::new_v4());
    let link_json = json!({ "kind": "same_identity", "to_ref": to_ref });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/persons/{person_id}/links"))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&link_json).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let link: LinkView = serde_json::from_slice(&body).unwrap();
    assert_eq!(link.to_ref, to_ref);

    // List — the bare array.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/persons/{person_id}/links"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let listed: Vec<LinkView> = serde_json::from_slice(&body).unwrap();
    assert_eq!(listed.len(), 1);

    // Withdraw — an empty object.
    let response = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/persons/{person_id}/links/{}", link.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let deleted: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(deleted, json!({}));
}

/// Whether `/api/records/verify` names `id` as mismatched.
async fn is_mismatched(app: &axum::Router, id: uuid::Uuid) -> bool {
    let report = record_integrity_report(app).await;
    report["mismatched"]
        .as_array()
        .expect("a mismatched list")
        .iter()
        .any(|m| m["id"].as_str() == Some(id.to_string().as_str()))
}

/// INT-V1: a record verifies as it is **stored**, not as the caller sent
/// it. A fresh record and an updated one both verify, and a row edited in
/// SQL is still flagged, so the first two checks cannot pass by verifying
/// nothing.
///
/// The payload carries what the stored record does not keep exactly as
/// sent: an address `use`, a sub-microsecond time of death, and every
/// child collection.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn a_written_record_verifies() {
    let app = common::create_test_router().await;
    let payload = json!({
        "name": {
            "use": "official",
            "family": format!("Verifies{}", uuid::Uuid::new_v4().simple()),
            "given": ["Written", "Stored"],
            "prefix": ["Dr"],
            "suffix": ["Jr"]
        },
        "additional_names": [
            { "use": "maiden", "family": "Before", "given": ["Ann"] },
            { "use": "nickname", "family": "Short", "given": ["Annie"] }
        ],
        "gender": "female",
        "birth_date": "1950-02-03",
        "deceased": true,
        "deceased_datetime": "2020-01-02T03:04:05.123456789Z",
        "marital_status": "M",
        "multiple_birth": false,
        "identifiers": [{
            "use": "official",
            "identifier_type": "SSN",
            "system": "http://hl7.org/fhir/sid/us-ssn",
            "value": format!("SSN-{}", uuid::Uuid::new_v4())
        }],
        "telecom": [
            { "system": "phone", "value": "+15550100", "use": "home" },
            { "system": "email", "value": "ann@example.org", "use": "work" }
        ],
        "addresses": [
            { "use": "home", "line1": "1 Main St", "city": "Springfield", "postal_code": "12345", "country": "US" },
            { "use": "work", "line1": "2 Side St", "city": "Shelbyville", "country": "US" }
        ],
        "documents": [{
            "document_type": "PASSPORT",
            "number": "P123",
            "issuing_country": "US",
            "issue_date": "2010-01-01",
            "expiry_date": "2030-01-01",
            "verified": true
        }],
        "emergency_contacts": [{
            "name": "Bob",
            "relationship": "spouse",
            "telecom": [{ "system": "phone", "value": "+15550101", "use": "mobile" }],
            "address": { "use": "home", "city": "Springfield" },
            "is_primary": true
        }],
        "photo": ["https://example.org/a.png"],
        "created_at": "2001-01-01T00:00:00.987654321Z",
        "updated_at": "2001-01-01T00:00:00.987654321Z"
    });
    let id = create_person(&app, &payload).await;
    assert!(
        !is_mismatched(&app, id).await,
        "a fresh record must verify: {}",
        record_integrity_report(&app).await
    );

    let mut changed = payload.clone();
    changed["id"] = json!(id);
    changed["marital_status"] = json!("W");
    changed["deceased_datetime"] = json!("2021-05-06T07:08:09.987654321Z");
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/persons/{id}"))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&changed).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        response.status().is_success(),
        "update failed: {:?}",
        response.status()
    );
    assert!(
        !is_mismatched(&app, id).await,
        "an updated record must verify: {}",
        record_integrity_report(&app).await
    );

    // And verification still catches a change made behind the service's
    // back, so the two checks above cannot pass by verifying nothing.
    let conn = common::db().await;
    sqlx::query(
        "UPDATE person_names SET family = family || ' (edited in SQL)' \
         WHERE person_id = $1 AND is_primary",
    )
    .bind(id)
    .execute(&conn)
    .await
    .expect("tamper with the row");
    assert!(
        is_mismatched(&app, id).await,
        "a row edited in SQL must be flagged"
    );
    // Leave no deliberately-corrupted record behind: the database is
    // shared with every other DB-gated target in this crate.
    common::purge_record(&conn, id).await;
}

/// AUD-C11: a soft-deleted person is still verified. It used to be
/// skipped, so an edit to it, or a deletion made in SQL, went unseen.
#[tokio::test]
#[ignore = "requires a running PostgreSQL database"]
async fn a_deleted_record_is_still_verified() {
    let app = common::create_test_router().await;
    let payload = |tag: &str| {
        json!({
            "name": { "family": format!("{tag}{}", uuid::Uuid::new_v4().simple()), "given": ["Ann"] },
            "gender": "female",
            "identifiers": [{
                "identifier_type": "SSN",
                "system": "http://hl7.org/fhir/sid/us-ssn",
                "value": format!("SSN-{}", uuid::Uuid::new_v4())
            }]
        })
    };
    let deleted = create_person(&app, &payload("Deleted")).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/persons/{deleted}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.status().is_success(), "{:?}", response.status());

    assert!(
        !is_mismatched(&app, deleted).await,
        "a deletion the service made must verify: {}",
        record_integrity_report(&app).await
    );

    let conn = common::db().await;
    sqlx::query(
        "UPDATE person_names SET family = family || ' (edited in SQL)' \
         WHERE person_id = $1 AND is_primary",
    )
    .bind(deleted)
    .execute(&conn)
    .await
    .expect("tamper");
    let flagged = is_mismatched(&app, deleted).await;
    common::purge_record(&conn, deleted).await;
    assert!(flagged, "an edit to a deleted record must be flagged");
}
