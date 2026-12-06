//! A thing sharing a globally unique identifier is a duplicate candidate whatever it is called (AUD-M16).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use serde_json::Value;
use thing_service::app::App;
use thing_service::db::{PgThingRepository, ThingRepository};
use thing_service::models::identifier::ThingIdentifier;
use thing_service::models::thing::Thing;

/// A name no other record resembles.
fn name() -> String {
    format!("zq{}", uuid::Uuid::new_v4().simple())
}

/// A thing carrying `identifier`.
fn with(identifier: ThingIdentifier) -> Thing {
    let mut thing = Thing::new(&name());
    thing.identifiers.push(identifier);
    thing
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_shared_identifier_under_another_name_is_flagged() {
    request::<App, _, _>(|request, ctx| async move {
        let repository = PgThingRepository::new(ctx.db.clone());
        let mut missed = Vec::new();
        let isbn = ThingIdentifier::isbn(&format!("978{}", uuid::Uuid::new_v4().simple()));
        let pairs = [("isbn", with(isbn.clone()), with(isbn))];
        for (case, stored, probe) in pairs {
            let id = repository
                .create(&stored)
                .await
                .expect("create")
                .id
                .to_string();
            let response = request
                .post("/api/things/check-duplicates")
                .json(&probe)
                .await;
            assert_eq!(response.status_code(), 200, "{case}");
            let body: Value = response.json();
            let found = body["candidates"][0]["thing"]["id"] == Value::String(id);
            if !(found && body["duplicates_found"] == Value::Bool(true)) {
                missed.push(case);
            }
        }
        assert!(missed.is_empty(), "duplicates not flagged: {missed:?}");
    })
    .await;
}
