//! DB-gated proof that an erasure takes the subject's name out of the
//! event outbox (UPD-4): published events are deleted, and one still to be
//! sent keeps its envelope but carries the tombstone name.
//!
//! Its **own test binary**, so the process-wide `transport()` `OnceLock`,
//! pinned to `outbox` here, does not leak into the request suite (see
//! `tests/outbox_audit.rs`).
//!
//! `#[ignore]`d: boots the app against Postgres. Run with
//! `cargo test --test erasure_outbox -- --ignored`.

#![allow(unsafe_code)]

use axa_test::prelude::*;
use care_pathway_matcher::CarePathway;
use care_pathway_service::app::App;
use care_pathway_service::streaming;
use serde_json::{Value, json};

/// Every outbox row for `pid`, oldest first.
async fn rows(ctx: &axa::AppContext, pid: uuid::Uuid) -> Vec<Value> {
    sqlx::query_scalar("SELECT payload FROM event_outbox WHERE entity_pid = $1 ORDER BY id")
        .bind(pid)
        .fetch_all(&ctx.db)
        .await
        .unwrap()
}

/// Mark every row for `pid` as published.
async fn publish(ctx: &axa::AppContext, pid: uuid::Uuid) {
    sqlx::query("UPDATE event_outbox SET published_at = now() WHERE entity_pid = $1")
        .bind(pid)
        .execute(&ctx.db)
        .await
        .unwrap();
}

/// `before` with only its name replaced.
fn renamed(before: &Value) -> Value {
    let mut after = before.clone();
    after["name"] = json!("(erased)");
    after
}

/// Erase `pid` over the API.
async fn erase(request: &axum_test::TestServer, pid: uuid::Uuid) {
    let erased = request
        .post(&format!("/api/care-pathways/{pid}/erase"))
        .await;
    assert_eq!(erased.status_code(), 200, "{}", erased.text());
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn an_erasure_takes_the_name_out_of_the_outbox() {
    // SAFETY: set before the app boots or any other thread reads it.
    unsafe {
        std::env::set_var(
            "CARE_PATHWAY_SEARCH_INDEX_PATH",
            std::env::temp_dir().join(format!(
                "care-pathway-erasure-outbox-index-{}",
                std::process::id()
            )),
        );
        std::env::set_var("CARE_PATHWAY_SEARCH_BOOT_REINDEX", "0");
        std::env::set_var("CARE_PATHWAY_EVENT_TRANSPORT", "outbox");
    }
    request::<App, _, _>(|request, ctx| async move {
        let mut pids = Vec::new();
        for name in ["Erased Subject", "Retired Twin", "Someone Else"] {
            let model = streaming::create_and_emit(&ctx.db, &CarePathway::new(name), None)
                .await
                .expect("create");
            pids.push(model.pid);
        }
        let (subject, twin, other) = (pids[0], pids[1], pids[2]);
        let enrolled = request
            .post(&format!("/api/care-pathways/{subject}/instances"))
            .json(&json!({"subject_ref": format!("person:{}", uuid::Uuid::new_v4())}))
            .await;
        assert_eq!(enrolled.status_code(), 200, "{}", enrolled.text());
        let instance: uuid::Uuid = enrolled.json::<Value>()["pid"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();

        // Sent: `created`. Still to send: `merged`, and the enrolment's link.
        publish(&ctx, subject).await;
        let merged = request
            .post("/api/care-pathways/merge")
            .json(&json!({"main_pid": subject, "duplicate_pid": twin}))
            .await;
        assert_eq!(merged.status_code(), 200, "{}", merged.text());
        let linked = request
            .post(&format!("/api/instances/{instance}/links"))
            .json(&json!({
                "kind": "continues_as",
                "to_ref": format!("patient_flow_stay:{}", uuid::Uuid::new_v4()),
            }))
            .await;
        assert_eq!(linked.status_code(), 200, "{}", linked.text());
        let before = rows(&ctx, subject).await;
        assert_eq!(before.len(), 2, "{before:?}");
        let link_before = rows(&ctx, instance).await;
        assert_eq!(link_before.len(), 1, "{link_before:?}");
        assert_eq!(link_before[0]["name"], "Erased Subject", "{link_before:?}");
        let other_before = rows(&ctx, other).await;

        erase(&request, subject).await;
        let after = rows(&ctx, subject).await;
        assert_eq!(after, [renamed(&before[1])], "sent gone, unsent renamed");
        assert_eq!(after[0]["merged_from"], twin.to_string());
        let link_after = rows(&ctx, instance).await;
        assert_eq!(
            link_after,
            [renamed(&link_before[0])],
            "the link still ships"
        );
        assert_eq!(rows(&ctx, other).await, other_before, "another record");
        let context: Value = sqlx::query_scalar(
            "SELECT context FROM audit_logs WHERE entity_pid = $1 AND action = 'erased'",
        )
        .bind(subject)
        .fetch_one(&ctx.db)
        .await
        .unwrap();
        assert_eq!(context["outbox_rows_cleared"], 3, "{context}");

        // An id with no record left is swept all the same.
        sqlx::query("DELETE FROM care_pathways WHERE pid = $1")
            .bind(other)
            .execute(&ctx.db)
            .await
            .unwrap();
        erase(&request, other).await;
        assert_eq!(rows(&ctx, other).await, [renamed(&other_before[0])]);
    })
    .await;
}
