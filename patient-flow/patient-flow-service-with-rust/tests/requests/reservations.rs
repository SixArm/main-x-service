//! A reserved bed takes only the patient it is reserved for (spec
//! `patient-journey.md`), by admission or transfer, including when an
//! allocation and a direct admission race for the same bed (AUD-G11).

use axa_test::prelude::*;
use patient_flow_service::app::App;
use serde_json::{Value, json};
use serial_test::serial;

use super::{a_person, seed_ward};

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
async fn a_transfer_into_a_reserved_bed_needs_the_patients_own_reservation() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", None, 3).await;
        let waiting = a_person();
        let mut stays = Vec::new();
        for (who, bed) in [(waiting.clone(), &beds[0]), (a_person(), &beds[1])] {
            let stay: Value = request
                .post("/api/stays")
                .json(&json!({
                    "person_ref": who, "display_name": "Reserved Patient",
                    "source": "ed", "bed_pid": bed,
                }))
                .await
                .json();
            stays.push(stay["pid"].as_str().expect("stay pid").to_string());
        }
        let asked: Value = request
            .post("/api/bed-requests")
            .json(&json!({
                "person_ref": waiting, "origin": "ed", "priority": "urgent",
                "target_ward_pid": ward,
            }))
            .await
            .json();
        let asked = asked["pid"].as_str().expect("request pid");
        request
            .post(&format!("/api/bed-requests/{asked}/allocate"))
            .json(&json!({ "bed_pid": beds[2] }))
            .await
            .assert_status_ok();
        let move_to_reserved = json!({ "to_bed_pid": beds[2], "reason": "capacity" });

        let other = request
            .post(&format!("/api/stays/{}/transfer", stays[1]))
            .json(&move_to_reserved)
            .await;
        assert_eq!(other.status_code(), 422, "{}", other.text());

        let own = request
            .post(&format!("/api/stays/{}/transfer", stays[0]))
            .json(&move_to_reserved)
            .await;
        assert_eq!(own.status_code(), 200, "{}", own.text());
        // The reservation is used up.
        let again = request
            .post(&format!("/api/bed-requests/{asked}/cancel"))
            .json(&json!({}))
            .await;
        assert_eq!(again.status_code(), 422, "{}", again.text());
        assert!(again.text().contains("fulfilled"), "{}", again.text());
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
async fn an_allocation_and_a_direct_admission_cannot_both_take_one_bed() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", None, 10).await;
        for bed in &beds {
            let asked: Value = request
                .post("/api/bed-requests")
                .json(&json!({
                    "person_ref": a_person(), "origin": "ed", "priority": "urgent",
                    "target_ward_pid": ward,
                }))
                .await
                .json();
            let asked = asked["pid"].as_str().expect("request pid");
            let allocate = async {
                request
                    .post(&format!("/api/bed-requests/{asked}/allocate"))
                    .json(&json!({ "bed_pid": bed }))
                    .await
                    .status_code()
                    .as_u16()
            };
            let admit = async {
                request
                    .post("/api/stays")
                    .json(&json!({
                        "person_ref": a_person(), "display_name": "Race Patient",
                        "source": "ed", "bed_pid": bed,
                    }))
                    .await
                    .status_code()
                    .as_u16()
            };
            let (allocated, admitted) = tokio::join!(allocate, admit);
            let mut statuses = [allocated, admitted];
            statuses.sort_unstable();
            assert_eq!(
                statuses,
                [200, 422],
                "allocate {allocated}, admit {admitted}"
            );
        }
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
async fn releasing_or_closing_a_reserved_bed_reopens_its_request() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", None, 2).await;
        for (bed, transition) in [(&beds[0], "release"), (&beds[1], "close")] {
            let ask = |who: String| {
                let (request, ward) = (&request, &ward);
                async move {
                    let asked: Value = request
                        .post("/api/bed-requests")
                        .json(&json!({
                            "person_ref": who, "origin": "ed", "priority": "urgent",
                            "target_ward_pid": ward,
                        }))
                        .await
                        .json();
                    asked["pid"].as_str().expect("request pid").to_string()
                }
            };
            let waiting = a_person();
            let first = ask(waiting.clone()).await;
            request
                .post(&format!("/api/bed-requests/{first}/allocate"))
                .json(&json!({ "bed_pid": bed }))
                .await
                .assert_status_ok();
            request
                .post(&format!("/api/beds/{bed}/state"))
                .json(&json!({ "transition": transition, "reason": "maintenance" }))
                .await
                .assert_status_ok();

            // The patient is waiting again, with no bed.
            let open: Value = request.get("/api/bed-requests?status=open").await.json();
            let ours = open
                .as_array()
                .expect("list")
                .iter()
                .find(|r| r["pid"] == first.as_str())
                .unwrap_or_else(|| panic!("{transition}: the request is open again: {open}"));
            assert!(ours["allocated_bed_pid"].is_null(), "{ours}");

            if transition == "close" {
                request
                    .post(&format!("/api/beds/{bed}/state"))
                    .json(&json!({ "transition": "reopen" }))
                    .await
                    .assert_status_ok();
            }
            // The bed goes to a second patient; the first cannot take it.
            let second = ask(a_person()).await;
            request
                .post(&format!("/api/bed-requests/{second}/allocate"))
                .json(&json!({ "bed_pid": bed }))
                .await
                .assert_status_ok();
            let taken = request
                .post("/api/stays")
                .json(&json!({
                    "person_ref": waiting, "display_name": "First Patient",
                    "source": "ed", "bed_pid": bed, "bed_request_pid": first,
                }))
                .await;
            assert_eq!(taken.status_code(), 422, "{transition}: {}", taken.text());
        }
    })
    .await;
}
