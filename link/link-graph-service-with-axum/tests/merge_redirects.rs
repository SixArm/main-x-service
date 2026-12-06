//! An edge that arrives after its endpoint was merged away names the
//! survivor (AUD-M25): topics are independent, a rebuild replays them in
//! any order, and the services' bulk reads still carry the old id.
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use entity_ref::{EdgeKind, EntityRef, EntityType};
use link_graph_service::app::App;
use link_graph_service::events::{Envelope, LinkedEvent, apply_event};
use link_graph_service::models::{ModelResult, edges};
use link_graph_service::reconcile::{self, AuthoritativeSource};
use serde_json::json;
use serial_test::serial;
use uuid::Uuid;

struct Fixed(Vec<LinkedEvent>);

#[async_trait::async_trait]
impl AuthoritativeSource for Fixed {
    fn entity(&self) -> EntityType {
        EntityType::Person
    }
    async fn fetch_all(&self) -> ModelResult<Vec<LinkedEvent>> {
        Ok(self.0.clone())
    }
}

fn envelope(entity: &str, pid: Uuid, kind: &str, data: &serde_json::Value) -> Envelope {
    serde_json::from_value(json!({
        "event_id": Uuid::new_v4(),
        "entity": entity,
        "pid": pid,
        "kind": kind,
        "seq": 1,
        "occurred_at": "2026-12-05T10:00:00Z",
        "data": data,
    }))
    .unwrap()
}

fn works_at(edge_id: Uuid, person: Uuid, organization: Uuid) -> LinkedEvent {
    LinkedEvent {
        edge_id,
        from_ref: EntityRef::new(EntityType::Person, person),
        to_ref: EntityRef::new(EntityType::Organization, organization),
        edge_kind: EdgeKind::WorksAt,
        role: None,
        confidence: None,
        provenance: "operator".into(),
        valid_from: None,
        valid_to: None,
    }
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test merge_redirects -- --ignored`"]
async fn an_edge_arriving_after_a_merge_names_the_survivor() {
    request::<App, _, _>(|_request, ctx| async move {
        let [first, second, third, person, edge] = std::array::from_fn(|_| Uuid::new_v4());
        let organization = |id| EntityRef::new(EntityType::Organization, id).to_string();
        let to = async || {
            edges::Model::find(&ctx.db, edge)
                .await
                .unwrap()
                .expect("the edge")
                .to_ref
        };

        // `first` into `second`, then `second` into `third`.
        for (survivor, merged_from) in [(second, first), (third, second)] {
            let data = json!({ "merged_from": merged_from });
            apply_event(&ctx.db, envelope("organization", survivor, "merged", &data))
                .await
                .unwrap();
        }

        // The link, written before either merge, is only now consumed.
        let linked = works_at(edge, person, first);
        let data = json!({
            "edge_id": edge,
            "from_ref": linked.from_ref.to_string(),
            "to_ref": linked.to_ref.to_string(),
            "edge_kind": "works_at",
            "provenance": "operator",
        });
        apply_event(&ctx.db, envelope("person", person, "linked", &data))
            .await
            .unwrap();
        assert_eq!(to().await, organization(third), "from the topic");

        // The edges are rebuilt from the service, which still says `first`.
        edges::Model::apply_unlinked(&ctx.db, edge).await.unwrap();
        reconcile::reconcile(&ctx.db, &Fixed(vec![linked]))
            .await
            .unwrap();
        assert_eq!(to().await, organization(third), "from reconciliation");
    })
    .await;
}
