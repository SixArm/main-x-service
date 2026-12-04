//! The bed-request demand board and cancellation: open requests list in
//! priority order (emergency, urgent, routine) with their live eligible-bed
//! count; cancelling an allocated request releases its reserved bed; a
//! request already cancelled, or unknown, cannot be cancelled again.

use axa_test::prelude::*;
use patient_flow_service::app::App;
use serde_json::{Value, json};
use serial_test::serial;

use super::{a_person, seed_ward};

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
async fn demand_board_order_and_cancellation() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", Some("respiratory"), 2).await;
        let mut pids = Vec::new();
        for priority in ["routine", "emergency", "urgent"] {
            let created: Value = request
                .post("/api/bed-requests")
                .json(&json!({
                    "person_ref": a_person(), "origin": "ed", "priority": priority,
                    "target_ward_pid": ward,
                }))
                .await
                .json();
            pids.push(created["pid"].as_str().expect("pid").to_string());
        }
        let (routine, emergency, urgent) = (&pids[0], &pids[1], &pids[2]);

        let board: Value = request.get("/api/bed-requests").await.json();
        let order: Vec<&str> = board
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["pid"].as_str())
            .filter(|p| pids.iter().any(|x| x == p))
            .collect();
        assert_eq!(
            order,
            vec![emergency.as_str(), urgent.as_str(), routine.as_str()],
            "{board}"
        );
        let ours = board
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["pid"] == *urgent)
            .unwrap();
        assert!(ours["eligible_beds"].as_u64().unwrap() >= 2, "{ours}");

        // Allocate, then cancel: the reserved bed is released.
        request
            .post(&format!("/api/bed-requests/{urgent}/allocate"))
            .json(&json!({ "bed_pid": beds[0] }))
            .await
            .assert_status_ok();
        let bed: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        assert_eq!(bed["state"], "reserved");
        let cancelled = request
            .post(&format!("/api/bed-requests/{urgent}/cancel"))
            .await;
        assert_eq!(cancelled.status_code(), 200, "{}", cancelled.text());
        assert_eq!(cancelled.json::<Value>()["status"], "cancelled");
        let bed: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        assert_ne!(
            bed["state"], "reserved",
            "the reservation is released: {bed}"
        );

        let again = request
            .post(&format!("/api/bed-requests/{urgent}/cancel"))
            .await;
        assert_eq!(again.status_code(), 422, "{}", again.text());
        let unknown = request
            .post(&format!(
                "/api/bed-requests/{}/cancel",
                uuid::Uuid::new_v4()
            ))
            .await;
        assert_eq!(unknown.status_code(), 404, "{}", unknown.text());

        // An open request with no allocation cancels too.
        let r = request
            .post(&format!("/api/bed-requests/{routine}/cancel"))
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());

        let cancelled: Value = request
            .get("/api/bed-requests?status=cancelled")
            .await
            .json();
        let row = cancelled
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["pid"] == *urgent)
            .expect("listed");
        assert_eq!(row["eligible_beds"], 0, "only open requests are counted");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// FLOW-1: two concurrent allocations of the same request to different beds
// commit at most one reservation; the losing bed stays available and the
// request + audit trail agree on the winning bed.
async fn concurrent_allocations_reserve_exactly_one_bed() {
    request::<App, _, _>(|request, ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", Some("respiratory"), 2).await;
        let created: Value = request
            .post("/api/bed-requests")
            .json(&json!({
                "person_ref": a_person(), "origin": "ed", "priority": "urgent",
                "target_ward_pid": ward,
            }))
            .await
            .json();
        let req_pid = created["pid"].as_str().expect("pid").to_string();

        let alloc = |bed: String| {
            let request = &request;
            let req_pid = req_pid.clone();
            async move {
                request
                    .post(&format!("/api/bed-requests/{req_pid}/allocate"))
                    .json(&json!({ "bed_pid": bed }))
                    .await
                    .status_code()
            }
        };
        let (s1, s2) = tokio::join!(alloc(beds[0].clone()), alloc(beds[1].clone()));
        let mut statuses = [s1.as_u16(), s2.as_u16()];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 422], "exactly one allocation wins");

        let b0: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        let b1: Value = request.get(&format!("/api/beds/{}", beds[1])).await.json();
        let mut states = [
            b0["state"].as_str().unwrap(),
            b1["state"].as_str().unwrap(),
        ];
        states.sort_unstable();
        assert_eq!(
            states,
            ["available", "reserved"],
            "losing bed must remain available: b0={b0}, b1={b1}"
        );
        let winning_bed = if b0["state"] == "reserved" {
            &beds[0]
        } else {
            &beds[1]
        };

        let allocated: Value = request
            .get("/api/bed-requests?status=allocated")
            .await
            .json();
        let req_row = allocated
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["pid"] == req_pid)
            .expect("winning request listed as allocated");
        assert_eq!(req_row["allocated_bed_pid"], winning_bed.as_str());

        let req_uuid: uuid::Uuid = req_pid.parse().unwrap();
        let audits: Vec<(String, Option<Value>)> = sqlx::query_as(
            "SELECT action, snapshot FROM audit_logs WHERE entity = 'bed_request' AND entity_pid = $1 AND action = 'bed_request_allocated'",
        )
        .bind(req_uuid)
        .fetch_all(&ctx.db)
        .await
        .unwrap();
        assert_eq!(audits.len(), 1, "exactly one allocation audit row");
        assert_eq!(
            audits[0].1.as_ref().and_then(|v| v["bed_pid"].as_str()),
            Some(winning_bed.as_str()),
            "audit row agrees with winning reservation"
        );
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// FLOW-1: racing allocation with cancellation always leaves the request
// cancelled and the bed available (never stranded reserved).
async fn concurrent_allocate_and_cancel_leaves_consistent_state() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", Some("respiratory"), 1).await;
        let created: Value = request
            .post("/api/bed-requests")
            .json(&json!({
                "person_ref": a_person(), "origin": "ed", "priority": "urgent",
                "target_ward_pid": ward,
            }))
            .await
            .json();
        let req_pid = created["pid"].as_str().expect("pid").to_string();

        let (alloc_res, cancel_res) = tokio::join!(
            request
                .post(&format!("/api/bed-requests/{req_pid}/allocate"))
                .json(&json!({ "bed_pid": beds[0] })),
            request.post(&format!("/api/bed-requests/{req_pid}/cancel")),
        );
        assert_eq!(
            cancel_res.status_code(),
            200,
            "cancel succeeds whether before or after allocate: {}",
            cancel_res.text()
        );
        assert!(
            matches!(alloc_res.status_code().as_u16(), 200 | 422),
            "allocate either preceded cancel (200) or saw cancelled (422): {}",
            alloc_res.status_code()
        );

        let bed: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        assert_eq!(
            bed["state"], "available",
            "bed must never be stranded reserved: {bed}"
        );
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// FLOW-2: admission refuses closed bays/wards (even without a request) and
// enforces request person, reserved bed, and status compatibility.
async fn admission_enforces_closures_and_request_compatibility() {
    request::<App, _, _>(|request, _ctx| async move {
        let (ward, beds) = seed_ward!(&request, "inpatient", Some("respiratory"), 2).await;
        let bed0: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        let bay_pid = bed0["bay_pid"].as_str().expect("bay_pid").to_string();
        let person_a = a_person();
        let person_b = a_person();

        // 1. Closed bay refuses direct admission with no side effects.
        request
            .put(&format!("/api/bays/{bay_pid}"))
            .json(&json!({ "closed_to_admissions": true }))
            .await
            .assert_status_ok();
        let r = request
            .post("/api/stays")
            .json(&json!({
                "person_ref": person_a, "display_name": "Bay Closed",
                "source": "ed", "bed_pid": beds[0],
            }))
            .await;
        assert_eq!(r.status_code(), 422, "closed bay must reject admit");
        let b0: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        assert_eq!(b0["state"], "available");

        // Reopen bay, close ward to admissions.
        request
            .put(&format!("/api/bays/{bay_pid}"))
            .json(&json!({ "closed_to_admissions": false }))
            .await
            .assert_status_ok();
        request
            .put(&format!("/api/wards/{ward}"))
            .json(&json!({ "closed_to_admissions": true }))
            .await
            .assert_status_ok();
        let r = request
            .post("/api/stays")
            .json(&json!({
                "person_ref": person_a, "display_name": "Ward Closed",
                "source": "ed", "bed_pid": beds[0],
            }))
            .await;
        assert_eq!(r.status_code(), 422, "closed ward must reject admit");
        let b0: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        assert_eq!(b0["state"], "available");

        // Reopen ward for request compatibility checks.
        request
            .put(&format!("/api/wards/{ward}"))
            .json(&json!({ "closed_to_admissions": false }))
            .await
            .assert_status_ok();
        let created: Value = request
            .post("/api/bed-requests")
            .json(&json!({
                "person_ref": person_a, "origin": "ed", "priority": "urgent",
                "target_ward_pid": ward,
            }))
            .await
            .json();
        let req_pid = created["pid"].as_str().expect("pid").to_string();
        request
            .post(&format!("/api/bed-requests/{req_pid}/allocate"))
            .json(&json!({ "bed_pid": beds[0] }))
            .await
            .assert_status_ok();

        // 2. Mismatched person refused; bed stays reserved, request stays allocated.
        let r = request
            .post("/api/stays")
            .json(&json!({
                "person_ref": person_b, "display_name": "Wrong Person",
                "source": "ed", "bed_pid": beds[0], "bed_request_pid": req_pid,
            }))
            .await;
        assert_eq!(r.status_code(), 422, "mismatched person must be rejected");
        let b0: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        assert_eq!(b0["state"], "reserved");

        // 3. Mismatched bed refused; bed 1 stays available, bed 0 stays reserved.
        let r = request
            .post("/api/stays")
            .json(&json!({
                "person_ref": person_a, "display_name": "Wrong Bed",
                "source": "ed", "bed_pid": beds[1], "bed_request_pid": req_pid,
            }))
            .await;
        assert_eq!(r.status_code(), 422, "mismatched bed must be rejected");
        let b1: Value = request.get(&format!("/api/beds/{}", beds[1])).await.json();
        assert_eq!(b1["state"], "available");

        // 4. Unknown request pid returns 404.
        let r = request
            .post("/api/stays")
            .json(&json!({
                "person_ref": person_a, "display_name": "Ghost Request",
                "source": "ed", "bed_pid": beds[0],
                "bed_request_pid": uuid::Uuid::new_v4(),
            }))
            .await;
        assert_eq!(r.status_code(), 404, "unknown bed_request_pid must be 404");

        // 5. Valid reserved admission commits stay, occupancy, and fulfillment.
        request
            .post("/api/stays")
            .json(&json!({
                "person_ref": person_a, "display_name": "Valid Patient",
                "source": "ed", "bed_pid": beds[0], "bed_request_pid": req_pid,
            }))
            .await
            .assert_status_ok();
        let b0: Value = request.get(&format!("/api/beds/{}", beds[0])).await.json();
        assert_eq!(b0["state"], "occupied");
        let fulfilled: Value = request
            .get("/api/bed-requests?status=fulfilled")
            .await
            .json();
        assert!(
            fulfilled
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["pid"] == req_pid),
            "request must be fulfilled"
        );

        // 6. Reusing the already-fulfilled request fails with 422.
        let r = request
            .post("/api/stays")
            .json(&json!({
                "person_ref": person_a, "display_name": "Double Fulfill",
                "source": "ed", "bed_pid": beds[1], "bed_request_pid": req_pid,
            }))
            .await;
        assert_eq!(r.status_code(), 422, "fulfilled request cannot be reused");
        let b1: Value = request.get(&format!("/api/beds/{}", beds[1])).await.json();
        assert_eq!(b1["state"], "available");
    })
    .await;
}
