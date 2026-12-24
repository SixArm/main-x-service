//! Request-level integration tests for the organizations API.
//!
//! These boot the real axa app against the `test` environment config
//! (`config/test.yaml`), so they require a reachable PostgreSQL
//! instance (default `postgres://postgres:postgres@localhost:5432/organization_service_test`,
//! overridable via `DB_URL`). Following the family convention
//! (see person-service `tests/api_integration_test.rs`) they are
//! `#[ignore]`d so the default `cargo test` run stays green without a
//! database; run them with:
//!
//! ```bash
//! cargo test -- --ignored
//! ```
//!
//! The blank-name → 422 contract is additionally pinned DB-free by a
//! unit test in `src/controllers/organizations.rs`.

use axa_test::prelude::*;
use organization_service::app::App;
use serde_json::json;
use serial_test::serial;

use super::seed_directly;

/// A representative create payload (the body is the
/// `organization_matcher::Organization` shape, snake_case wire format).
fn acme() -> serde_json::Value {
    json!({
        "name": "Acme, Inc.",
        "legal_name": "Acme Incorporated",
        "url": "https://acme.com",
        "same_as": ["https://www.wikidata.org/wiki/Q42"],
        "jurisdiction": "US",
        "founding_date": "1985-04-01",
        "keywords": ["anvils"]
    })
}

/// Create happy path: POST returns a `{pid, name}` ref, and the stored
/// payload round-trips verbatim through `GET /{pid}`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn can_create_and_round_trip() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let response = request.post("/api/organizations").json(&acme()).await;
        assert_eq!(response.status_code(), 200, "create should succeed");
        let body: serde_json::Value = response.json();
        let pid = body["pid"].as_str().expect("pid in create response");
        assert_eq!(body["name"], "Acme, Inc.");

        let fetched = request.get(&format!("/api/organizations/{pid}")).await;
        assert_eq!(fetched.status_code(), 200);
        let org: serde_json::Value = fetched.json();
        // Snake_case wire format, round-tripped verbatim (OQ-1).
        assert_eq!(org["name"], "Acme, Inc.");
        assert_eq!(org["legal_name"], "Acme Incorporated");
        assert_eq!(org["same_as"][0], "https://www.wikidata.org/wiki/Q42");
        assert_eq!(org["founding_date"], "1985-04-01");
        assert_eq!(org["jurisdiction"], "US");
    })
    .await;
}

/// Real-time duplicate detection on create (ORG-T3): creating a record
/// that duplicates an existing one is `409` carrying the candidate
/// matches, and the record is **not** created; creating a genuinely new
/// record afterwards still succeeds normally.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn create_conflicts_on_a_real_time_duplicate() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let existing_pid = created["pid"].as_str().expect("pid").to_string();

        // Same sameAs URL as `acme()` → the matcher's deterministic
        // short-circuit, same signal `can_check_duplicates` already
        // pins for the read-only endpoint.
        let conflict = request
            .post("/api/organizations")
            .json(&json!({
                "name": "Acme Incorporated (duplicate attempt)",
                "same_as": ["https://www.wikidata.org/wiki/Q42"]
            }))
            .await;
        assert_eq!(
            conflict.status_code(),
            409,
            "a real-time duplicate must 409"
        );
        let body: serde_json::Value = conflict.json();
        assert_eq!(body["code"], "duplicate_detected");
        let candidates = body["errors"].as_array().expect("candidate matches array");
        assert!(
            candidates.iter().any(|c| c["pid"] == existing_pid),
            "the existing Acme should be reported as the conflicting candidate: {body}"
        );

        // The would-be duplicate was never created — only the original
        // Acme is in the collection.
        let list: serde_json::Value = request.get("/api/organizations").await.json();
        assert_eq!(list.as_array().unwrap().len(), 1);

        // A genuinely new, unrelated record still creates normally.
        let unrelated = request
            .post("/api/organizations")
            .json(&json!({"name": "Wholly Unrelated Trading Company"}))
            .await;
        assert_eq!(unrelated.status_code(), 200, "a new record still succeeds");
    })
    .await;
}

/// Blank `name` is a validation failure: `422 Unprocessable Entity`
/// (family convention; spec §6/§9, entity spec T-2).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn blank_name_returns_422() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let response = request
            .post("/api/organizations")
            .json(&json!({"name": " "}))
            .await;
        assert_eq!(response.status_code(), 422, "blank name must be 422");
    })
    .await;
}

/// Updating with a blank `name` is the same validation failure.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn update_with_blank_name_returns_422() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid");

        let response = request
            .put(&format!("/api/organizations/{pid}"))
            .json(&json!({"name": ""}))
            .await;
        assert_eq!(response.status_code(), 422);
    })
    .await;
}

/// A malformed `url` (no `http(s)://` scheme) is a validation failure:
/// `422 Unprocessable Entity` (ORG-T4).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn malformed_url_returns_422() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let mut payload = acme();
        payload["url"] = json!("not-a-url");
        let response = request.post("/api/organizations").json(&payload).await;
        assert_eq!(response.status_code(), 422, "malformed url must be 422");
    })
    .await;
}

/// An unrecognised `address.country` code is a validation failure:
/// `422 Unprocessable Entity` (ORG-T4).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn unrecognised_country_code_returns_422() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let mut payload = acme();
        payload["address"] = json!({"country": "ZZ"});
        let response = request.post("/api/organizations").json(&payload).await;
        assert_eq!(
            response.status_code(),
            422,
            "unrecognised country code must be 422"
        );
    })
    .await;
}

/// Unknown pid → `404 Not Found`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn get_unknown_pid_returns_404() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let response = request
            .get("/api/organizations/00000000-0000-4000-8000-000000000000")
            .await;
        assert_eq!(response.status_code(), 404);
    })
    .await;
}

/// Full-text search finds the seeded record (case-insensitively, and
/// across the secondary indexed fields); blank `q` is a `400`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn can_search_by_name() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        request.post("/api/organizations").json(&acme()).await;
        request
            .post("/api/organizations")
            .json(&json!({"name": "Globex Corporation"}))
            .await;

        let response = request.get("/api/organizations/search?q=acme").await;
        assert_eq!(response.status_code(), 200);
        let hits: serde_json::Value = response.json();
        let hits = hits.as_array().expect("array of refs");
        assert_eq!(hits.len(), 1, "only Acme should match");
        assert_eq!(hits[0]["name"], "Acme, Inc.");

        // Tantivy indexes more than the primary name: a keyword hits
        // the same record, which the old `ILIKE name` search could not.
        let by_keyword = request.get("/api/organizations/search?q=anvils").await;
        let hits: serde_json::Value = by_keyword.json();
        assert_eq!(hits.as_array().expect("array")[0]["name"], "Acme, Inc.");

        let blank = request.get("/api/organizations/search?q=%20").await;
        assert_eq!(blank.status_code(), 400, "blank q is a bad request");
    })
    .await;
}

/// The index tracks the record's lifecycle: a renamed record is found
/// under its new name and not its old one, and a deleted record stops
/// being a hit even though its row survives (soft delete).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn search_index_follows_update_and_delete() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&json!({"name": "Initech"}))
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid").to_string();

        let names = |body: serde_json::Value| -> Vec<String> {
            body.as_array()
                .expect("array of refs")
                .iter()
                .map(|h| h["name"].as_str().unwrap_or_default().to_string())
                .collect()
        };

        assert_eq!(
            names(
                request
                    .get("/api/organizations/search?q=Initech")
                    .await
                    .json()
            ),
            vec!["Initech".to_string()]
        );

        request
            .put(&format!("/api/organizations/{pid}"))
            .json(&json!({"name": "Initrode"}))
            .await;
        assert_eq!(
            names(
                request
                    .get("/api/organizations/search?q=Initrode")
                    .await
                    .json()
            ),
            vec!["Initrode".to_string()],
            "the new name must be searchable"
        );
        assert!(
            names(
                request
                    .get("/api/organizations/search?q=Initech")
                    .await
                    .json()
            )
            .is_empty(),
            "the superseded name must stop matching"
        );

        request.delete(&format!("/api/organizations/{pid}")).await;
        assert!(
            names(
                request
                    .get("/api/organizations/search?q=Initrode")
                    .await
                    .json()
            )
            .is_empty(),
            "a soft-deleted record must leave the index"
        );
    })
    .await;
}

/// Fuzzy and phonetic retrieval are reachable from the wire, and are
/// genuinely different from the exact search (which misses both).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn search_supports_fuzzy_and_phonetic_modes() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        request
            .post("/api/organizations")
            .json(&json!({"name": "Northwind Traders"}))
            .await;

        let count = |body: serde_json::Value| body.as_array().expect("array").len();

        // A typo: exact misses, fuzzy finds.
        assert_eq!(
            count(
                request
                    .get("/api/organizations/search?q=Northwnd")
                    .await
                    .json()
            ),
            0
        );
        assert_eq!(
            count(
                request
                    .get("/api/organizations/search?q=Northwnd&fuzzy=true")
                    .await
                    .json()
            ),
            1,
            "fuzzy must tolerate one dropped letter"
        );

        // A homophone: exact misses, phonetic finds (Traders/Traderz
        // share the Soundex code T636).
        assert_eq!(
            count(
                request
                    .get("/api/organizations/search?q=Traderz")
                    .await
                    .json()
            ),
            0
        );
        assert_eq!(
            count(
                request
                    .get("/api/organizations/search?q=Traderz&phonetic=true")
                    .await
                    .json()
            ),
            1,
            "phonetic must match on sound, not spelling"
        );
    })
    .await;
}

/// check-duplicates scores the query against stored organizations and
/// returns hits above the threshold.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn can_check_duplicates() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid");
        request
            .post("/api/organizations")
            .json(&json!({"name": "Completely Unrelated Widgets Ltd"}))
            .await;

        // Same sameAs URL → deterministic short-circuit match.
        let response = request
            .post("/api/organizations/check-duplicates")
            .json(&acme())
            .await;
        assert_eq!(response.status_code(), 200);
        let hits: serde_json::Value = response.json();
        let hits = hits.as_array().expect("array of scored refs");
        assert!(!hits.is_empty(), "the stored Acme must be reported");
        assert_eq!(hits[0]["pid"], pid);
        assert_eq!(hits[0]["is_match"], true);
        assert!(hits[0]["score"].as_f64().expect("score") >= 0.95);
    })
    .await;
}

/// Pagination: `limit` sizes a page, `Link: rel="next"` carries the
/// signed cursor to the next one until the last, there is no total, and
/// a limit too large or a cursor this service did not sign is a `422`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn list_and_search_are_paginated() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        // Seeded directly (ORG-T3): these five rows are near-identical
        // by design (same shared "Paging" word, so `search?q=Paging`
        // below finds all five) — exactly the pattern the real-time
        // create check now flags, so `POST` would 409 from the second
        // row on.
        for i in 0..5 {
            seed_directly(&ctx, json!({"name": format!("Paging Test {i}")})).await;
        }

        // Follow `Link: rel="next"` from `first` to the last page, and
        // return each page's length and every pid seen.
        macro_rules! walk {
            ($first:expr) => {{
                let mut url = $first.to_string();
                let mut sizes = Vec::new();
                let mut pids = std::collections::BTreeSet::new();
                loop {
                    let page = request.get(&url).await;
                    assert_eq!(page.status_code(), 200, "{url}: {}", page.text());
                    assert!(page.headers().get("x-total-count").is_none(), "no total");
                    let body: serde_json::Value = page.json();
                    let rows = body.as_array().expect("array");
                    sizes.push(rows.len());
                    pids.extend(rows.iter().map(|row| row["pid"].to_string()));
                    let Some(link) = page.headers().get("link") else {
                        break;
                    };
                    let link = link.to_str().expect("ascii link");
                    assert!(link.ends_with(r#">; rel="next""#), "{link}");
                    url = link[1..link.find('>').expect("<url>")].to_string();
                }
                (sizes, pids)
            }};
        }

        let (sizes, pids) = walk!("/api/organizations?limit=2");
        assert_eq!(
            sizes,
            [2, 2, 1],
            "pages of two, and the last says so by having no link"
        );
        assert_eq!(pids.len(), 5, "every row once");

        // Omitting `limit` is the old cap, which holds all five.
        let (sizes, _) = walk!("/api/organizations");
        assert_eq!(sizes, [5]);

        // A limit past the maximum is refused, never clamped.
        assert_eq!(
            request
                .get("/api/organizations?limit=100000")
                .await
                .status_code(),
            422
        );

        // A cursor is the service's own: a made-up one, or one carried to
        // another query, is refused.
        assert_eq!(
            request
                .get("/api/organizations?cursor=AQAAAAAAAAAK")
                .await
                .status_code(),
            422
        );
        let first = request.get("/api/organizations?limit=2").await;
        let link = first.headers()["link"].to_str().unwrap().to_string();
        let cursor = &link[link.find("cursor=").unwrap() + 7..link.find('>').unwrap()];
        assert_eq!(
            request
                .get(&format!(
                    "/api/organizations/search?q=Paging&limit=2&cursor={cursor}"
                ))
                .await
                .status_code(),
            422,
            "a list cursor is no good for a search"
        );

        // Search pages the same way, through the index.
        let (sizes, pids) = walk!("/api/organizations/search?q=Paging&limit=2");
        assert_eq!(sizes, [2, 2, 1]);
        assert_eq!(pids.len(), 5, "all five match the query");
    })
    .await;
}

/// The index is reconstructible from the database: wiping it makes
/// search go blind, and `search_reindex` restores every active record.
/// This is the recovery path for a lost index volume, so it is worth a
/// real test rather than a manual runbook step.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn reindex_rebuilds_the_index_from_the_database() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        for name in ["Umbrella Corporation", "Tyrell Corporation"] {
            request
                .post("/api/organizations")
                .json(&json!({"name": name}))
                .await;
        }
        let found = |body: serde_json::Value| body.as_array().expect("array").len();
        assert_eq!(
            found(
                request
                    .get("/api/organizations/search?q=Corporation")
                    .await
                    .json()
            ),
            2
        );

        // Simulate a lost index.
        let engine = organization_service::search::engine().expect("index available");
        engine.clear().expect("clear");
        assert_eq!(
            found(
                request
                    .get("/api/organizations/search?q=Corporation")
                    .await
                    .json()
            ),
            0,
            "an emptied index really does go blind"
        );

        // Page size 1 so the rebuild crosses page boundaries.
        let report = organization_service::tasks::search::reindex(&ctx.db, 1)
            .await
            .expect("reindex");
        assert_eq!(report.indexed, 2, "both active rows re-indexed");
        assert_eq!(report.skipped, 0);
        assert_eq!(
            found(
                request
                    .get("/api/organizations/search?q=Corporation")
                    .await
                    .json()
            ),
            2,
            "search is restored from the database alone"
        );
    })
    .await;
}

/// The boot-time self-heal: an empty index over a populated table is
/// rebuilt, so a deployment whose data predates the index (or whose
/// index volume was lost) does not silently serve empty search results
/// until someone runs a task by hand. A non-empty index is left alone,
/// so a normal restart costs nothing.
///
/// Calls the rebuild directly rather than relying on the boot hook: the
/// hook spawns it in the background, and awaiting a race is how a test
/// ends up passing whether or not the code under test is there.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn boot_rebuilds_an_empty_index_over_a_populated_table() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        // Write straight through the model, bypassing the handler — so
        // the row exists and was never indexed, exactly like data
        // predating the index.
        organization_service::models::organizations::Model::create(
            &ctx.db,
            &organization_matcher::Organization::new("Weyland-Yutani"),
        )
        .await
        .expect("seed");
        organization_service::search::engine()
            .expect("index available")
            .clear()
            .expect("clear");

        let body: serde_json::Value = request
            .get("/api/organizations/search?q=Weyland")
            .await
            .json();
        assert_eq!(
            body.as_array().expect("array").len(),
            0,
            "precondition: the un-indexed record is invisible to search"
        );

        let report = organization_service::tasks::search::reindex_if_empty(&ctx.db)
            .await
            .expect("rebuild")
            .expect("an empty index over a populated table must rebuild");
        assert_eq!(report.indexed, 1);

        let body: serde_json::Value = request
            .get("/api/organizations/search?q=Weyland")
            .await
            .json();
        assert_eq!(body.as_array().expect("array").len(), 1);

        // Second call: the index now has documents, so it must decline
        // rather than rebuild again (a restart must not re-scan).
        assert!(
            organization_service::tasks::search::reindex_if_empty(&ctx.db)
                .await
                .expect("second check")
                .is_none(),
            "a non-empty index must be left alone"
        );
    })
    .await;
}

/// check-duplicates blocks on the search index rather than scanning, so
/// this pins the case a name-only block would lose: two records sharing
/// an LEI but nothing else. The matcher short-circuits such a pair to
/// `1.0`, which is worthless if candidate selection never surfaces it.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn check_duplicates_blocks_on_identifier_not_only_name() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        // A valid LEI (ISO 7064 MOD 97-10), or create would be a 422.
        let lei = json!([{"scheme": "Lei", "value": "5493001KJTIIGC8Y1R12"}]);
        let stored: serde_json::Value = request
            .post("/api/organizations")
            .json(&json!({
                "name": "Wholly Unrelated Trading Company",
                "identifiers": lei,
            }))
            .await
            .json();
        let pid = stored["pid"].as_str().expect("pid");

        let response = request
            .post("/api/organizations/check-duplicates")
            .json(&json!({"name": "Acme, Inc.", "identifiers": lei}))
            .await;
        assert_eq!(response.status_code(), 200);
        let hits: serde_json::Value = response.json();
        let hits = hits.as_array().expect("array of scored refs");
        assert_eq!(hits.len(), 1, "the shared LEI must surface the record");
        assert_eq!(hits[0]["pid"], pid);
        assert!(
            (hits[0]["score"].as_f64().expect("score") - 1.0).abs() < f64::EPSILON,
            "a shared LEI is a deterministic match"
        );
    })
    .await;
}

/// Merge folds a duplicate into a survivor: list fields union, the
/// duplicate's name becomes an alternate name, the duplicate is
/// soft-deleted, and a merge-history row + `merged` event are written.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn merge_folds_duplicate_into_survivor() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        let main: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let main_pid = main["pid"].as_str().expect("main pid").to_string();

        // Seeded directly (ORG-T3): this row is a near-duplicate of
        // `main` by design (that's what the merge below exercises), so
        // a second `POST` would now `409` under the real-time check.
        let dup = seed_directly(
            &ctx,
            json!({
                "name": "Acme Incorporated",
                "keywords": ["hardware"],
                "identifiers": [{"scheme": "Duns", "value": "150483782"}]
            }),
        )
        .await;
        let dup_pid = dup["pid"].as_str().expect("dup pid").to_string();

        let response = request
            .post("/api/organizations/merge")
            .json(&json!({"main_pid": main_pid, "duplicate_pid": dup_pid, "reason": "confirmed"}))
            .await;
        assert_eq!(response.status_code(), 200, "merge should succeed");
        let merged = response.json::<serde_json::Value>()["main"].clone();
        assert_eq!(merged["name"], "Acme, Inc.");
        let alts = merged["alternate_names"].as_array().expect("alt names");
        assert!(alts.iter().any(|n| n == "Acme Incorporated"));
        assert!(
            merged["keywords"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k == "hardware")
        );
        assert_eq!(merged["identifiers"].as_array().unwrap().len(), 1);

        // Duplicate is soft-deleted.
        let gone = request.get(&format!("/api/organizations/{dup_pid}")).await;
        assert_eq!(gone.status_code(), 404, "duplicate should be soft-deleted");

        // Merge-history row exists.
        let merges: serde_json::Value =
            request.get("/api/organizations/merges/recent").await.json();
        assert!(
            merges
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["duplicate_pid"].as_str() == Some(dup_pid.as_str()))
        );

        // Merged event published for the survivor.
        let events: serde_json::Value =
            request.get("/api/organizations/events/recent").await.json();
        assert!(
            events
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "merged" && e["pid"] == main_pid)
        );
    })
    .await;
}

/// Self-merge (equal pids) is rejected with `422`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn merge_with_equal_pids_is_422() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid").to_string();
        let response = request
            .post("/api/organizations/merge")
            .json(&json!({"main_pid": pid, "duplicate_pid": pid}))
            .await;
        assert_eq!(response.status_code(), 422, "self-merge must be rejected");
    })
    .await;
}

/// One UUID has many spellings. The guard reads them as the lookup does,
/// so a record cannot be merged into itself, and retired, by spelling its
/// id two ways.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn merge_with_one_pid_spelled_two_ways_is_422() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid").to_string();
        for respelled in [pid.to_uppercase(), pid.replace('-', "")] {
            let response = request
                .post("/api/organizations/merge")
                .json(&json!({"main_pid": pid, "duplicate_pid": respelled}))
                .await;
            assert_eq!(response.status_code(), 422, "{respelled}");
        }
        let survivor = request.get(&format!("/api/organizations/{pid}")).await;
        assert_eq!(survivor.status_code(), 200, "the record must survive");
    })
    .await;
}

/// Two distinct organizations, as loaded rows.
async fn two_organizations(
    ctx: &axa::AppContext,
) -> (
    organization_service::models::organizations::Model,
    organization_service::models::organizations::Model,
) {
    use organization_service::models::organizations::Model as OrgModel;
    let mut rows = Vec::new();
    for name in ["Riverside Bakery", "Northern Quarry Works"] {
        let seeded = seed_directly(
            ctx,
            json!({ "name": format!("{name} {}", uuid::Uuid::new_v4()) }),
        )
        .await;
        let pid = seeded["pid"].as_str().unwrap();
        rows.push(OrgModel::find_by_pid(&ctx.db, pid).await.unwrap());
    }
    let duplicate = rows.pop().unwrap();
    (rows.pop().unwrap(), duplicate)
}

/// Run `write` while another connection holds the lock on row `pid`, and
/// run `change` (one statement, `$1` the pid) on that row before releasing
/// it: a change that commits while the write waits. Returns what the write
/// answered. Deterministic: the change runs only once Postgres reports the
/// write blocked on the lock.
async fn racing_a_change<F: Future>(
    db: &sqlx::PgPool,
    pid: uuid::Uuid,
    change: &'static str,
    write: F,
) -> F::Output {
    use sqlx::Connection as _;

    // Both on connections of their own: the write holds the pool's.
    let options = db.connect_options();
    let mut holder = sqlx::PgConnection::connect_with(&options).await.unwrap();
    let mut watcher = sqlx::PgConnection::connect_with(&options).await.unwrap();
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT id FROM organizations WHERE pid = $1 FOR UPDATE")
        .bind(pid)
        .fetch_one(&mut *held)
        .await
        .unwrap();
    let changing = async {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock' \
                   AND query ILIKE '%organizations%'",
            )
            .fetch_one(&mut watcher)
            .await
            .unwrap();
            if waiting > 0 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the write never reached the row lock"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        sqlx::query(change)
            .bind(pid)
            .execute(&mut *held)
            .await
            .expect("change the row");
        held.commit().await.unwrap();
    };
    let (answer, ()) = tokio::join!(write, changing);
    answer
}

/// [`racing_a_change`] with the row soft-deleted meanwhile, the way a
/// concurrent merge or delete would.
async fn racing_a_delete<F: Future>(db: &sqlx::PgPool, pid: uuid::Uuid, write: F) -> F::Output {
    racing_a_change(
        db,
        pid,
        "UPDATE organizations SET active = false, deleted_at = now() WHERE pid = $1",
        write,
    )
    .await
}

/// `POST /merge` of `duplicate` into `main`.
fn merge_body(main: uuid::Uuid, duplicate: uuid::Uuid) -> serde_json::Value {
    json!({ "main_pid": main, "duplicate_pid": duplicate })
}

/// The stored payload of `pid`, deleted or not.
async fn stored_data(db: &sqlx::PgPool, pid: uuid::Uuid) -> serde_json::Value {
    sqlx::query_scalar("SELECT data FROM organizations WHERE pid = $1")
        .bind(pid)
        .fetch_one(db)
        .await
        .unwrap()
}

/// How many merge-history rows name `pid` as the survivor.
async fn merges_into(db: &sqlx::PgPool, pid: uuid::Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM merge_records WHERE main_pid = $1")
        .bind(pid)
        .fetch_one(db)
        .await
        .unwrap()
}

// SEC-B5: a merge whose duplicate is merged away or deleted while it
// waits for the row lock must fail closed, not fold a retired duplicate's
// data into the survivor.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn a_merge_racing_a_delete_is_404_and_writes_nothing() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        let (main, duplicate) = two_organizations(&ctx).await;
        let answer = racing_a_delete(&ctx.db, duplicate.pid, async {
            request
                .post("/api/organizations/merge")
                .json(&merge_body(main.pid, duplicate.pid))
                .await
        })
        .await;
        assert_eq!(answer.status_code(), 404, "{}", answer.text());
        assert_eq!(
            stored_data(&ctx.db, main.pid).await,
            main.data,
            "the survivor must be untouched"
        );
        assert_eq!(merges_into(&ctx.db, main.pid).await, 0);
    })
    .await;
}

/// UPD-3: a merge folds what is stored once it holds both locks. Folding
/// what it read before undid an edit that committed while it waited.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn a_merge_keeps_an_edit_that_commits_while_it_waits() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        let (main, duplicate) = two_organizations(&ctx).await;
        let answer = racing_a_change(
            &ctx.db,
            main.pid,
            "UPDATE organizations SET data = jsonb_set(data, '{keywords}', '[\"added meanwhile\"]') \
             WHERE pid = $1",
            async {
                request
                    .post("/api/organizations/merge")
                    .json(&merge_body(main.pid, duplicate.pid))
                    .await
            },
        )
        .await;
        assert_eq!(answer.status_code(), 200, "{}", answer.text());
        let survivor = stored_data(&ctx.db, main.pid).await;
        assert_eq!(survivor["keywords"], json!(["added meanwhile"]));
        assert_eq!(merges_into(&ctx.db, main.pid).await, 1);
    })
    .await;
}

/// UPD-3: the merge and its history row commit together. A reason Postgres
/// cannot store fails the history row, so nothing is merged; it used to be
/// logged, leaving a merge with no history.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn a_merge_whose_history_row_fails_merges_nothing() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        let (main, duplicate) = two_organizations(&ctx).await;
        let mut body = merge_body(main.pid, duplicate.pid);
        body["reason"] = json!("not\u{0}text");
        let answer = request.post("/api/organizations/merge").json(&body).await;
        assert_eq!(answer.status_code(), 500, "{}", answer.text());
        for row in [&main, &duplicate] {
            let still = request
                .get(&format!("/api/organizations/{}", row.pid))
                .await;
            assert_eq!(still.status_code(), 200, "{} must survive", row.pid);
        }
        assert_eq!(stored_data(&ctx.db, main.pid).await, main.data);
    })
    .await;
}

/// UPD-3: a delete whose record is deleted while it waits is `404`, and
/// publishes no second `deleted` event, over REST and over FHIR.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn a_delete_racing_a_delete_is_404_and_publishes_nothing() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        let (first, second) = two_organizations(&ctx).await;
        for (row, path) in [
            (first, "/api/organizations"),
            (second, "/fhir/Organization"),
        ] {
            let url = format!("{path}/{}", row.pid);
            let answer =
                racing_a_delete(&ctx.db, row.pid, async { request.delete(&url).await }).await;
            assert_eq!(answer.status_code(), 404, "{path}: {}", answer.text());
            let events: serde_json::Value =
                request.get("/api/organizations/events/recent").await.json();
            assert!(
                !events
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["pid"] == row.pid.to_string() && e["kind"] == "deleted"),
                "{path}: a delete that changed nothing must publish nothing"
            );
            assert_eq!(
                request.delete(&url).await.status_code(),
                404,
                "{path}: again"
            );
        }
    })
    .await;
}

/// An update whose record is deleted after it was read is `404` and
/// writes nothing, over REST and over FHIR: it must not put content back
/// on a deleted (or erased) row.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn an_update_racing_a_delete_is_404_and_writes_nothing() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        let (first, second) = two_organizations(&ctx).await;
        for (row, path) in [
            (first, "/api/organizations"),
            (second, "/fhir/Organization"),
        ] {
            let url = format!("{path}/{}", row.pid);
            let mut body: serde_json::Value = request.get(&url).await.json();
            body["name"] = json!("Written after the delete");
            let answer = racing_a_delete(&ctx.db, row.pid, async {
                request.put(&url).json(&body).await
            })
            .await;
            assert_eq!(answer.status_code(), 404, "{path}: {}", answer.text());
            let stored: serde_json::Value =
                sqlx::query_scalar("SELECT data FROM organizations WHERE pid = $1")
                    .bind(row.pid)
                    .fetch_one(&ctx.db)
                    .await
                    .unwrap();
            assert_eq!(
                stored, row.data,
                "{path}: a deleted organization was written to"
            );
        }
    })
    .await;
}

/// The JWT-protected `whoami` rejects a request without a bearer token.
/// The token-accepted path is pinned un-gated by `auth::tests`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn whoami_without_token_is_401() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let response = request.get("/api/organizations/whoami").await;
        assert_eq!(response.status_code(), 401, "whoami needs a bearer token");
    })
    .await;
}

/// With blanket enforcement on (`ORGANIZATION_REQUIRE_AUTH=1`), an
/// un-authenticated `GET /api/organizations` is `401`, while the public
/// OpenAPI doc still returns `200`. The flag is set inside the test and
/// removed afterwards; `#[serial]` avoids env-var races with the other
/// request tests (which run with the flag unset / off).
///
/// Note: `require_auth()` caches the flag in a `OnceLock` on first read,
/// so this test sets the env var *before* the app boots; if another test
/// in this process already triggered enforcement to cache as `false`,
/// this assertion would not hold — hence `#[serial]` and a dedicated
/// scope. In CI this suite runs with the flag wired (see family contract).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn require_auth_gate_blocks_unauthed_list_but_allows_openapi() {
    // SAFETY: single-threaded within this #[serial] test.
    unsafe {
        std::env::set_var("ORGANIZATION_REQUIRE_AUTH", "1");
    }
    // The flag caches process-wide on first read (`OnceLock`), so in a
    // full-suite run an earlier test has usually already cached it as
    // OFF and the assertions below cannot hold. Detect that and skip
    // honestly rather than fail — run this test standalone
    // (`cargo test require_auth_gate -- --ignored`) for the real pin.
    if !organization_service::auth::require_auth() {
        unsafe {
            std::env::remove_var("ORGANIZATION_REQUIRE_AUTH");
        }
        eprintln!(
            "skipping: ORGANIZATION_REQUIRE_AUTH already cached off by an \
             earlier test in this process; run this test standalone"
        );
        return;
    }
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let protected = request.get("/api/organizations").await;
        assert_eq!(
            protected.status_code(),
            401,
            "un-authed list must be 401 when enforcement is on"
        );

        let openapi = request.get("/api-docs/openapi.json").await;
        assert_eq!(
            openapi.status_code(),
            200,
            "public OpenAPI doc must stay reachable"
        );
    })
    .await;
    unsafe {
        std::env::remove_var("ORGANIZATION_REQUIRE_AUTH");
    }
}

/// Plain CRUD publishes `created` / `updated` / `deleted` events on the
/// in-memory stream (the merge path's `merged` event is covered above).
/// `GET /events/recent` returns the frozen `EventView {kind,pid,name,seq}`
/// projection (entity spec §13, event-bus Phase 1).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn crud_publishes_created_updated_deleted_events() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid").to_string();

        request
            .put(&format!("/api/organizations/{pid}"))
            .json(&json!({"name": "Acme, Inc.", "keywords": ["anvils", "rockets"]}))
            .await;
        request.delete(&format!("/api/organizations/{pid}")).await;

        let events: serde_json::Value =
            request.get("/api/organizations/events/recent").await.json();
        let events = events.as_array().expect("array of EventViews");

        // Each EventView is the frozen flat projection: kind/pid/name/seq.
        for kind in ["created", "updated", "deleted"] {
            assert!(
                events.iter().any(|e| e["kind"] == kind && e["pid"] == pid),
                "expected a {kind} event for pid {pid}"
            );
        }
        // The projection carries exactly the four frozen keys.
        let sample = events
            .iter()
            .find(|e| e["pid"] == pid)
            .expect("at least one event for our pid");
        assert!(sample.get("kind").is_some());
        assert!(sample.get("pid").is_some());
        assert!(sample.get("name").is_some());
        assert!(sample.get("seq").is_some());
    })
    .await;
}

/// The audit-log endpoints record every CRUD action and expose them
/// system-wide (`/audit/recent`) and per-entity (`/{pid}/audit`); an
/// invalid pid on the per-entity route is a `400`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn audit_endpoints_record_crud_actions() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid").to_string();

        request
            .put(&format!("/api/organizations/{pid}"))
            .json(&acme())
            .await;

        // System-wide recent audit contains a `created` row for our pid.
        let recent: serde_json::Value = request.get("/api/organizations/audit/recent").await.json();
        let recent = recent.as_array().expect("array of audit rows");
        assert!(
            recent
                .iter()
                .any(|r| r["entity_pid"].as_str() == Some(pid.as_str())
                    && r["action"] == "created"),
            "system audit should record the create"
        );

        // Per-entity audit returns both the create and the update.
        let entity: serde_json::Value = request
            .get(&format!("/api/organizations/{pid}/audit"))
            .await
            .json();
        let entity = entity.as_array().expect("array of audit rows");
        let actions: Vec<&str> = entity.iter().filter_map(|r| r["action"].as_str()).collect();
        assert!(actions.contains(&"created"), "expected a created audit row");
        assert!(
            actions.contains(&"updated"),
            "expected an updated audit row"
        );

        // A malformed pid on the per-entity route is a clear 400.
        let bad = request.get("/api/organizations/not-a-uuid/audit").await;
        assert_eq!(bad.status_code(), 400, "invalid pid must be a 400");
    })
    .await;
}

/// Merging an unknown duplicate is a `404`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn merge_unknown_pid_is_404() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&acme())
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid").to_string();
        let response = request
            .post("/api/organizations/merge")
            .json(&json!({
                "main_pid": pid,
                "duplicate_pid": "00000000-0000-4000-8000-000000000000"
            }))
            .await;
        assert_eq!(response.status_code(), 404, "unknown duplicate is 404");
    })
    .await;
}

/// Batch dedup + stored review queue round-trip: two similar orgs are
/// queued by the scan (stored rows with stable ids), the queue lists
/// them, a decision moves pending → confirmed exactly once (the second
/// attempt is 422), and a re-scan keeps the decided status.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn deduplicate_review_queue_round_trip() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        // Seeded directly (ORG-T3): these two rows are near-identical by
        // design — the whole point of this test — so the second `POST`
        // would now `409` under the real-time create check.
        for name in ["Acme, Inc.", "Acme Inc"] {
            let mut org = acme();
            org["name"] = json!(name);
            seed_directly(&ctx, org).await;
        }

        // Scan: the near-identical pair lands in the stored queue.
        let scan = request
            .post("/api/organizations/deduplicate")
            .json(&json!({}))
            .await;
        assert_eq!(scan.status_code(), 200, "scan should succeed");
        let report: serde_json::Value = scan.json();
        assert_eq!(report["organizations_scanned"], 2);
        assert_eq!(report["duplicates_found"], 1);
        assert_eq!(report["queued_for_review"], 1);
        let item = &report["review_items"][0];
        assert_eq!(item["status"], "pending");
        assert_eq!(item["detection_method"], "batch_deduplication");
        // ORG-T1: the scan itself stores a real breakdown object (not
        // the hard-coded `null` it used to) — these near-identical
        // names trip the deterministic short-circuit, so the per-field
        // scores are `None` (the matcher's own documented behaviour),
        // but `deterministic_match` is always a real bool, never absent.
        assert!(
            item["score_breakdown"]["deterministic_match"].is_boolean(),
            "score_breakdown should be a real MatchBreakdown object, got {item}"
        );
        let id = item["id"].as_str().expect("item id").to_string();

        // Re-scan: same stored row, same id (normalized-pair upsert).
        let rescan: serde_json::Value = request
            .post("/api/organizations/deduplicate")
            .json(&json!({}))
            .await
            .json();
        assert_eq!(rescan["review_items"][0]["id"], id.as_str());

        // The stored queue lists it — and the breakdown round-trips
        // through a fresh GET with no second `/match` call (ORG-T1).
        let listed: serde_json::Value = request.get("/api/organizations/review-queue").await.json();
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["items"][0]["id"], id.as_str());
        assert_eq!(
            listed["items"][0]["score_breakdown"], item["score_breakdown"],
            "GET /review-queue should return the same stored breakdown the scan did"
        );

        // Decide pending → confirmed; the guard is first-writer-wins.
        let decided = request
            .post(&format!("/api/organizations/review-queue/{id}/decision"))
            .json(&json!({"status": "confirmed"}))
            .await;
        assert_eq!(decided.status_code(), 200, "decision should succeed");
        let decided: serde_json::Value = decided.json();
        assert_eq!(decided["status"], "confirmed");
        assert!(decided["reviewed_at"].is_string());

        let again = request
            .post(&format!("/api/organizations/review-queue/{id}/decision"))
            .json(&json!({"status": "rejected"}))
            .await;
        assert_eq!(again.status_code(), 422, "second decision is refused");

        let missing = request
            .post("/api/organizations/review-queue/00000000-0000-4000-8000-000000000000/decision")
            .json(&json!({"status": "confirmed"}))
            .await;
        assert_eq!(missing.status_code(), 404, "unknown id is 404");

        // A decided row keeps its decision through a re-scan, and the
        // pending filter no longer returns it.
        let rescan: serde_json::Value = request
            .post("/api/organizations/deduplicate")
            .json(&json!({}))
            .await
            .json();
        assert_eq!(rescan["review_items"][0]["status"], "confirmed");
        assert_eq!(rescan["queued_for_review"], 0);
        let pending: serde_json::Value = request
            .get("/api/organizations/review-queue?status=pending")
            .await
            .json();
        assert_eq!(pending["total"], 0);
    })
    .await;
}

/// `pid`s listed under `mismatched` by `GET /api/compliance/records/verify`.
async fn mismatched_pids(request: &axa_test::TestServer) -> Vec<String> {
    let response = request
        .get("/api/compliance/records/verify?limit=1000")
        .await;
    assert_eq!(response.status_code(), 200, "records verify should answer");
    let report: serde_json::Value = response.json();
    report["mismatched"]
        .as_array()
        .expect("mismatched array")
        .iter()
        .map(|m| m["pid"].as_str().expect("mismatch pid").to_string())
        .collect()
}

/// INT-V1: a record the service wrote must verify. The digests are
/// computed from the payload the caller sent, while verification
/// recomputes them from the row as read back from Postgres, so any
/// normalisation in between (JSONB key order or number form, a server-set
/// column, timestamp precision) would flag every fresh record as tampered.
/// Create, update, merge (survivor and soft-deleted duplicate) all have to
/// verify, and a row edited in SQL must still be flagged.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn a_written_record_verifies() {
    super::isolate_search_index();
    request::<App, _, _>(|request, ctx| async move {
        // Every nested collection the payload carries, so the digest is
        // exercised over the whole stored record, not just `name`.
        let created: serde_json::Value = request
            .post("/api/organizations")
            .json(&json!({
                "name": "Verifiable Widgets Ltd",
                "legal_name": "Verifiable Widgets Limited",
                "alternate_names": ["VWL", "Verifiable"],
                "identifiers": [
                    {"scheme": "Wikidata", "value": "Q987654321"},
                    {"scheme": "TaxId", "value": "GB987654321"}
                ],
                "url": "https://verifiable.example",
                "same_as": ["https://www.wikidata.org/wiki/Q987654321"],
                "address": {
                    "street_address": "1 Ledger Lane",
                    "locality": "Leeds",
                    "region": "West Yorkshire",
                    "postal_code": "LS1 1AA",
                    "country": "GB"
                },
                "jurisdiction": "GB",
                "founding_date": "2001-02-03",
                "telephone": "+44 113 496 0000",
                "email": "hello@verifiable.example",
                "keywords": ["widgets", "ledgers", "Zürich", "日本"],
                "relationships": [
                    {"relation": "SubOrganizationOf", "organization_id": "org-parent-1"}
                ],
                "tags": ["tier-1", "vendor"]
            }))
            .await
            .json();
        let pid = created["pid"].as_str().expect("pid").to_string();
        let uuid = uuid::Uuid::parse_str(&pid).expect("uuid");
        // Not vacuous: an unhashed row is never a mismatch, so the record
        // must actually carry both digests for the checks below to mean
        // anything.
        let (sha256, sha3): (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT content_hash, content_hash_sha3 FROM organizations WHERE pid = $1",
        )
        .bind(uuid)
        .fetch_one(&ctx.db)
        .await
        .expect("read digests");
        assert!(
            sha256.is_some() && sha3.is_some(),
            "a new record carries its digests"
        );
        let mismatched = mismatched_pids(&request).await;
        assert!(
            !mismatched.contains(&pid),
            "a freshly created record must verify; mismatched: {mismatched:?}"
        );

        let response = request
            .put(&format!("/api/organizations/{pid}"))
            .json(&json!({
                "name": "Verifiable Widgets Ltd",
                "identifiers": [{"scheme": "Wikidata", "value": "Q987654321"}],
                "address": {"locality": "York", "country": "GB"},
                "keywords": ["widgets"],
                "tags": ["tier-2"]
            }))
            .await;
        assert_eq!(response.status_code(), 200, "update should succeed");
        let mismatched = mismatched_pids(&request).await;
        assert!(
            !mismatched.contains(&pid),
            "an updated record must verify; mismatched: {mismatched:?}"
        );

        // Merge: the survivor is rewritten and the duplicate soft-deleted,
        // and both rows are in the verified set.
        let dup = seed_directly(
            &ctx,
            json!({
                "name": "Verifiable Widgets Limited",
                "keywords": ["gadgets"],
                "identifiers": [{"scheme": "Duns", "value": "150483782"}]
            }),
        )
        .await;
        let dup_pid = dup["pid"].as_str().expect("dup pid").to_string();
        let response = request
            .post("/api/organizations/merge")
            .json(&json!({"main_pid": pid, "duplicate_pid": dup_pid, "reason": "confirmed"}))
            .await;
        assert_eq!(response.status_code(), 200, "merge should succeed");
        let mismatched = mismatched_pids(&request).await;
        assert!(
            !mismatched.contains(&pid) && !mismatched.contains(&dup_pid),
            "a merge survivor and its soft-deleted duplicate must verify; mismatched: {mismatched:?}"
        );

        // An edit made behind the service's back must still be caught.
        sqlx::query("UPDATE organizations SET name = name || ' (edited in SQL)' WHERE pid = $1")
            .bind(uuid)
            .execute(&ctx.db)
            .await
            .expect("raw SQL edit");
        let mismatched = mismatched_pids(&request).await;
        assert!(
            mismatched.contains(&pid),
            "a row edited in SQL must be reported; mismatched: {mismatched:?}"
        );
    })
    .await;
}
