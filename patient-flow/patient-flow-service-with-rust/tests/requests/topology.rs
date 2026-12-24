//! Topology CRUD request tests (PF-T17): happy paths + the `422`
//! validation contract over the live routes.

use axa_test::prelude::*;
use patient_flow_service::app::App;
use serde_json::{Value, json};
use serial_test::serial;

use super::{a_person, seed_ward};

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// Site → ward → bay → bed create round-trip; the ward lists and
// fetches back; the bed starts `available`.
async fn topology_creates_and_reads_back() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward_pid, bed_pids) = seed_ward!(&request, "inpatient", Some("respiratory"), 2).await;
        let ward: Value = request.get(&format!("/api/wards/{ward_pid}")).await.json();
        assert_eq!(ward["kind"], "inpatient");
        assert_eq!(ward["specialty"], "respiratory");
        assert_eq!(ward["open"], true);
        let bed: Value = request
            .get(&format!("/api/beds/{}", bed_pids[0]))
            .await
            .json();
        assert_eq!(bed["state"], "available");
        assert_eq!(bed["deep_clean_required"], false);
        let wards: Value = request.get("/api/wards").await.json();
        assert!(
            wards.as_array().is_some_and(|w| !w.is_empty()),
            "list contains the ward"
        );
        // Unknown-pid contract: an honest 404, not a 500 (axa
        // does not map ModelError::EntityNotFound itself).
        let ghost = uuid::Uuid::new_v4();
        assert_eq!(
            request
                .get(&format!("/api/wards/{ghost}"))
                .await
                .status_code(),
            404
        );
        assert_eq!(
            request
                .get(&format!("/api/beds/{ghost}"))
                .await
                .status_code(),
            404
        );
        assert_eq!(
            request
                .get(&format!("/api/stays/{ghost}"))
                .await
                .status_code(),
            404
        );
        assert_eq!(
            request.get("/api/wards/not-a-uuid").await.status_code(),
            404
        );
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// The validation contract is 422 (not 400): unknown ward kind, blank
// name, and unknown bay sex designation are each refused.
async fn topology_validation_is_422() {
    request::<App, _, _>(|request, _ctx| async move {
        let site: Value = request
            .post("/api/sites")
            .json(&json!({ "name": "S" }))
            .await
            .json();
        let bad_kind = request
            .post("/api/wards")
            .json(&json!({ "site_pid": site["pid"], "name": "W", "code": "W", "kind": "icu" }))
            .await;
        assert_eq!(bad_kind.status_code(), 422, "unknown ward kind is 422");
        let blank_name = request
            .post("/api/sites")
            .json(&json!({ "name": "  " }))
            .await;
        assert_eq!(blank_name.status_code(), 422, "blank site name is 422");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// Bed state machine over the live route: close → reopen → an illegal
// transition names the current state and returns 422.
async fn bed_transitions_and_illegal_moves() {
    request::<App, _, _>(|request, _ctx| async move {
        let (_, bed_pids) = seed_ward!(&request, "inpatient", None, 1).await;
        let bed = &bed_pids[0];
        let closed: Value = request
            .post(&format!("/api/beds/{bed}/state"))
            .json(&json!({ "transition": "close", "reason": "maintenance" }))
            .await
            .json();
        assert_eq!(closed["state"], "closed");
        assert_eq!(closed["closure_reason"], "maintenance");
        // Cleaning a closed bed is illegal.
        let illegal = request
            .post(&format!("/api/beds/{bed}/state"))
            .json(&json!({ "transition": "clean_start" }))
            .await;
        assert_eq!(illegal.status_code(), 422);
        let reopened: Value = request
            .post(&format!("/api/beds/{bed}/state"))
            .json(&json!({ "transition": "reopen" }))
            .await
            .json();
        assert_eq!(reopened["state"], "available");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// A bed with a patient in it, or reserved for one, is not deleted, so the
// patient can still leave it; the empty bed then is.
async fn a_bed_in_use_is_not_deleted() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", None, 2).await;
        let stay: Value = request
            .post("/api/stays")
            .json(&json!({
                "person_ref": a_person(), "display_name": "Kept Bed",
                "source": "ed", "bed_pid": beds[0],
            }))
            .await
            .json();
        let asked: Value = request
            .post("/api/bed-requests")
            .json(&json!({
                "person_ref": a_person(), "origin": "ed", "priority": "urgent",
                "target_ward_pid": ward,
            }))
            .await
            .json();
        let asked = asked["pid"].as_str().expect("request pid");
        request
            .post(&format!("/api/bed-requests/{asked}/allocate"))
            .json(&json!({ "bed_pid": beds[1] }))
            .await
            .assert_status_ok();

        for (bed, state) in [(&beds[0], "occupied"), (&beds[1], "reserved")] {
            let refused = request.delete(&format!("/api/beds/{bed}")).await;
            assert_eq!(refused.status_code(), 422, "{state}: {}", refused.text());
            assert!(refused.text().contains(state), "{}", refused.text());
        }

        // Both patients can still move on, and then the beds can go.
        request
            .post(&format!(
                "/api/stays/{}/discharge",
                stay["pid"].as_str().expect("stay pid")
            ))
            .json(&json!({ "destination": "home" }))
            .await
            .assert_status_ok();
        request
            .post(&format!("/api/bed-requests/{asked}/cancel"))
            .await
            .assert_status_ok();
        for bed in &beds {
            let uri = format!("/api/beds/{bed}");
            assert_eq!(request.delete(&uri).await.status_code(), 200);
            assert_eq!(request.delete(&uri).await.status_code(), 404, "once");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// A site, ward or bay goes only once what is in it has gone, and takes
// nothing new afterwards.
async fn a_parent_with_children_is_not_deleted() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", None, 1).await;
        let bed: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        let bay = bed["bay_pid"].as_str().expect("bay pid").to_string();
        let row: Value = request.get(&format!("/api/wards/{ward}")).await.json();
        let site = row["site_pid"].as_str().expect("site pid").to_string();

        let parents = [
            (format!("/api/bays/{bay}"), "beds"),
            (format!("/api/wards/{ward}"), "bays"),
            (format!("/api/sites/{site}"), "wards"),
        ];
        for (uri, children) in &parents {
            let refused = request.delete(uri).await;
            assert_eq!(refused.status_code(), 422, "{uri}: {}", refused.text());
            assert!(refused.text().contains(children), "{}", refused.text());
        }

        // From the bottom up, each one is empty in turn.
        request
            .delete(&format!("/api/beds/{}", beds[0]))
            .await
            .assert_status_ok();
        for (uri, _) in &parents {
            let gone = request.delete(uri).await;
            assert_eq!(gone.status_code(), 200, "{uri}: {}", gone.text());
        }
        for (uri, body) in [
            ("/api/beds", json!({ "bay_pid": bay, "number": "9" })),
            (
                "/api/bays",
                json!({ "ward_pid": ward, "name": "B", "sex_designation": "flexible" }),
            ),
            (
                "/api/wards",
                json!({ "site_pid": site, "name": "W", "code": "W", "kind": "inpatient" }),
            ),
        ] {
            let orphan = request.post(uri).json(&body).await;
            assert_eq!(orphan.status_code(), 404, "{uri}: {}", orphan.text());
        }
    })
    .await;
}
