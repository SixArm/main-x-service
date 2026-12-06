//! The `merged` event a merge writes to the outbox names the record it
//! retired, which the link-graph aggregator needs to move its edges
//! (AUD-G11).
//!
//! `#[ignore]`d: boots the app against Postgres. Its own binary, because the
//! event transport is read once per process.

#![allow(unsafe_code)]

use axa_test::prelude::*;
use care_pathway_matcher::CarePathway;
use care_pathway_service::app::App;
use care_pathway_service::models::care_pathways::Model;
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_merge_event_names_the_retired_record() {
    // SAFETY: set before the app boots or any other thread reads it.
    unsafe { std::env::set_var("CARE_PATHWAY_EVENT_TRANSPORT", "outbox") };
    request::<App, _, _>(|request, ctx| async move {
        let main = Model::create(&ctx.db, &CarePathway::new("Alpha"))
            .await
            .expect("create");
        let dup = Model::create(&ctx.db, &CarePathway::new("Omega"))
            .await
            .expect("create");
        let response = request
            .post("/api/care-pathways/merge")
            .json(&json!({"main_pid": main.pid, "duplicate_pid": dup.pid}))
            .await;
        assert_eq!(response.status_code(), 200, "{}", response.text());
        let (payload,): (Value,) =
            sqlx::query_as("SELECT payload FROM event_outbox WHERE payload->>'kind' = 'merged'")
                .fetch_one(&ctx.db)
                .await
                .expect("one merged event");
        assert_eq!(payload["pid"], main.pid.to_string(), "{payload}");
        assert_eq!(payload["merged_from"], dup.pid.to_string(), "{payload}");
    })
    .await;
}
