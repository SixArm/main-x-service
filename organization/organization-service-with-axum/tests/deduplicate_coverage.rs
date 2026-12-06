//! The batch scan reaches a duplicate more than one page of records away
//! (AUD-M22).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use organization_matcher::Organization;
use organization_service::app::App;
use organization_service::models::organizations::Model;
use serde_json::{Value, json};
use uuid::Uuid;

/// Whether the response's `review_items` holds the pair `{a, b}`.
fn has_pair(body: &Value, a: Uuid, b: Uuid) -> bool {
    let (a, b) = (a.to_string(), b.to_string());
    body["review_items"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            let text = item.to_string();
            text.contains(&a) && text.contains(&b)
        })
    })
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test deduplicate_coverage -- --ignored"]
async fn a_pair_more_than_a_page_apart_is_found_and_the_scan_continues() {
    request::<App, _, _>(|request, ctx| async move {
        let index = organization_service::search::engine().expect("search index");
        let token = Uuid::new_v4().simple().to_string();
        let name = format!("Distant zq{token}");
        let create = async |name: &str| {
            let org = Organization::new(name);
            let pid = Model::create(&ctx.db, &org).await.expect("create").pid;
            tokio::task::spawn_blocking(move || index.index_organization(pid, &org))
                .await
                .expect("join")
                .expect("index");
            pid
        };
        let old = create(&name).await;
        // More than a page of unrelated records between the two.
        sqlx::query(
            "INSERT INTO organizations (pid, name, data, active)
             SELECT gen_random_uuid(), n, jsonb_build_object('name', n), TRUE
             FROM (SELECT $1 || ' ' || md5(g::text) AS n
                   FROM generate_series(1, 10) AS g) AS filler",
        )
        .bind(format!("filler{token}"))
        .execute(&ctx.db)
        .await
        .expect("fillers");
        let new = create(&name).await;

        // A threshold only the identical names reach.
        let first: Value = {
            let response = request
                .post("/api/organizations/deduplicate")
                .json(&json!({ "threshold": 0.99, "limit": 5 }))
                .await;
            assert_eq!(response.status_code(), 200);
            response.json()
        };
        let next = first["next_after"].as_str().map(str::to_string);
        let found = has_pair(&first, old, new);
        let second: Value = {
            let response = request
                .post("/api/organizations/deduplicate")
                .json(&json!({ "threshold": 0.99, "limit": 5, "after": next }))
                .await;
            assert_eq!(response.status_code(), 200);
            response.json()
        };
        let unknown = request
            .post("/api/organizations/deduplicate")
            .json(&json!({ "after": Uuid::new_v4() }))
            .await
            .status_code();
        let too_big = request
            .post("/api/organizations/deduplicate")
            .json(&json!({ "limit": 1001 }))
            .await
            .status_code();
        sqlx::query("DELETE FROM organizations WHERE name LIKE $1")
            .bind(format!("filler{token}%"))
            .execute(&ctx.db)
            .await
            .expect("clean up");

        assert!(found, "the distant pair was not queued");
        assert!(next.is_some(), "no way to continue");
        assert_eq!(first["all_records_scanned"], false);
        assert_eq!(first["all_pairs_compared"], false);
        assert!(second["organizations_scanned"].as_u64() > Some(0));
        assert_eq!(second["all_records_scanned"], false, "a continuation");
        assert_eq!(unknown, 422);
        assert_eq!(too_big, 422);
        assert_eq!(first["organizations_scanned"], 5);
    })
    .await;
}
