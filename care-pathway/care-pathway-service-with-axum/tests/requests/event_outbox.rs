//! DB-gated integration tests for the durable event bus Phase-2
//! transactional outbox (`agents/share/event-bus.md` §3, §5).
//!
//! These boot the real axa app against the `test` environment config, so
//! they require a reachable PostgreSQL instance and are therefore
//! `#[ignore]`d (run with `cargo test -- --ignored`). They exercise the
//! exact write path the `outbox` transport takes in the CRUD handlers:
//! one transaction spanning the `care_pathways` insert **and** the
//! `event_outbox` insert, so the two commit or roll back together.
//!
//! The pure envelope→row mapping and the transport-string parsing are
//! pinned DB-free in `src/models/event_outbox.rs` and `src/streaming.rs`.

use axa_test::prelude::*;
use care_pathway_matcher::CarePathway;
use care_pathway_service::app::App;
use care_pathway_service::models::care_pathways::Model as PathwayModel;
use care_pathway_service::models::event_outbox::{self, OutboxInsert};
use care_pathway_service::streaming::{ENTITY, Envelope, EventKind, SCHEMA_VERSION};
use serial_test::serial;
use uuid::Uuid;

/// Build a `Created` envelope for a freshly-created pathway row.
fn created_envelope(model: &PathwayModel) -> Envelope {
    Envelope {
        event_id: Uuid::new_v4(),
        schema_version: SCHEMA_VERSION,
        entity: ENTITY,
        kind: EventKind::Created,
        pid: model.pid.to_string(),
        seq: 1,
        actor: None,
        name: model.name.clone(),
        data: None,
        merged_from: None,
    }
}

/// Outbox happy path: creating a care pathway writes BOTH the pathway row
/// and exactly one `event_outbox` row, in one transaction. This mirrors
/// the `outbox`-transport CRUD handler path (`streaming::create_and_emit`).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn outbox_create_writes_pathway_and_one_event_atomically() {
    super::isolate_search_index();
    request::<App, _, _>(|_request, ctx| async move {
        let pathway = CarePathway::new("Outbox Stroke Pathway");

        // One transaction spanning the entity insert and the outbox insert.
        let mut txn = ctx.db.begin().await.expect("begin tx");
        let model = PathwayModel::create(&mut *txn, &pathway)
            .await
            .expect("create pathway");
        let env = created_envelope(&model);
        OutboxInsert::from_envelope(&env, chrono::Utc::now().into())
            .expect("map envelope")
            .insert_on(&mut *txn)
            .await
            .expect("enqueue outbox row");
        txn.commit().await.expect("commit tx");

        // The pathway row persisted...
        let pathway_count = PathwayModel::count_all(&ctx.db)
            .await
            .expect("count pathways");
        assert_eq!(pathway_count, 1, "the care pathway row committed");

        // ...and exactly one outbox row for it, unpublished, correctly mapped.
        let rows = event_outbox::Model::for_entity(&ctx.db, model.pid)
            .await
            .expect("load outbox rows");
        assert_eq!(
            rows.len(),
            1,
            "exactly one event_outbox row for the pathway"
        );
        assert_eq!(rows[0].kind, "created");
        assert_eq!(rows[0].entity, "care_pathway");
        assert_eq!(rows[0].event_id, env.event_id);
        assert!(
            rows[0].published_at.is_none(),
            "the row starts unpublished (the relay stamps it)"
        );
    })
    .await;
}

/// Outbox atomicity: a failure before commit rolls back BOTH the pathway
/// row and its `event_outbox` row — neither is left behind. This is the
/// crash window the outbox closes (no committed change without its event,
/// and no event without its committed change).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn outbox_failure_rolls_back_both_writes() {
    super::isolate_search_index();
    request::<App, _, _>(|_request, ctx| async move {
        let pathway = CarePathway::new("Rollback Sepsis Pathway");

        let mut txn = ctx.db.begin().await.expect("begin tx");
        let model = PathwayModel::create(&mut *txn, &pathway)
            .await
            .expect("create pathway");
        let env = created_envelope(&model);
        OutboxInsert::from_envelope(&env, chrono::Utc::now().into())
            .expect("map envelope")
            .insert_on(&mut *txn)
            .await
            .expect("enqueue outbox row");
        // Simulate a handler error after both writes but before commit:
        // roll the whole transaction back.
        txn.rollback().await.expect("rollback tx");

        // Neither write survived — the two are all-or-nothing.
        let pathway_count = PathwayModel::count_all(&ctx.db)
            .await
            .expect("count pathways");
        assert_eq!(pathway_count, 0, "the care pathway insert rolled back");
        let event_count = event_outbox::Model::count_all(&ctx.db)
            .await
            .expect("count outbox rows");
        assert_eq!(event_count, 0, "the event insert rolled back with it");
    })
    .await;
}
