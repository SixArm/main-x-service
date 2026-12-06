//! A place sharing a GLN is a duplicate candidate whatever it is called (AUD-M16).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use place_service::app::App;
use place_service::db::{PgPlaceRepository, PlaceRepository};
use place_service::models::identifier::{IdentifierType, PlaceIdentifier};
use place_service::models::place::Place;
use serde_json::Value;

/// A name no other record resembles.
fn name() -> String {
    format!("zq{}", uuid::Uuid::new_v4().simple())
}

/// A GLN no other run has used.
fn gln() -> String {
    format!("{:013}", uuid::Uuid::new_v4().as_u128() % 10_u128.pow(13))
}

/// A place carrying `gln` in its own field.
fn in_field(gln: &str) -> Place {
    let mut place = Place::new(&name());
    place.global_location_number = Some(gln.to_string());
    place
}

/// A place carrying `gln` among its identifiers.
fn in_identifiers(gln: &str) -> Place {
    let mut place = Place::new(&name());
    place.identifiers.push(PlaceIdentifier::new(
        IdentifierType::GlobalLocationNumber,
        gln,
    ));
    place
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_shared_identifier_under_another_name_is_flagged() {
    request::<App, _, _>(|request, ctx| async move {
        let repository = PgPlaceRepository::new(ctx.db.clone());
        let mut missed = Vec::new();
        let (a, b, c) = (gln(), gln(), gln());
        let pairs = [
            (
                "identifier to identifier",
                in_identifiers(&a),
                in_identifiers(&a),
            ),
            ("field to field", in_field(&b), in_field(&b)),
            ("identifier to field", in_identifiers(&c), in_field(&c)),
        ];
        for (case, stored, probe) in pairs {
            let id = repository
                .create(&stored)
                .await
                .expect("create")
                .id
                .to_string();
            let response = request
                .post("/api/places/check-duplicates")
                .json(&probe)
                .await;
            assert_eq!(response.status_code(), 200, "{case}");
            let body: Value = response.json();
            let found = body["candidates"][0]["place"]["id"] == Value::String(id);
            if !(found && body["duplicates_found"] == Value::Bool(true)) {
                missed.push(case);
            }
        }
        assert!(missed.is_empty(), "duplicates not flagged: {missed:?}");
    })
    .await;
}
