//! Two changes to one stay, person or bay at the same time. Each test
//! holds the first change open on its own transaction, starts the second
//! over HTTP, waits until Postgres shows it blocked, and only then commits
//! the first, so the order is fixed rather than raced for.

use std::time::Duration;

use axa_test::prelude::*;
use chrono::Utc;
use patient_flow_service::app::App;
use patient_flow_service::models::{bays, beds, infection_flags, stays};
use serde_json::{Value, json};
use serial_test::serial;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::persistence::two_connection_pool;
use super::{a_person, seed_ward};

/// Wait until a session of this database waits for a lock, then commit
/// `first`. Gives up waiting after five seconds, so a request that never
/// blocks fails its own assertion instead of hanging.
async fn commit_once_blocked(pool: &PgPool, first: Transaction<'_, Postgres>) {
    for _ in 0..200 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(pool)
        .await
        .expect("lock waits");
        if waiting > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    first.commit().await.expect("commit the first change");
}

/// Admit a new patient into this bed; the stay's pid.
macro_rules! admit {
    ($request:expr, $bed:expr) => {
        async {
            let stay = $request
                .post("/api/stays")
                .json(&json!({
                    "person_ref": a_person(), "display_name": "Concurrent Patient",
                    "source": "ed", "bed_pid": $bed, "edd": "2026-12-30",
                }))
                .await;
            assert_eq!(stay.status_code(), 200, "{}", stay.text());
            let pid = stay.json::<Value>()["pid"]
                .as_str()
                .expect("pid")
                .to_string();
            $request
                .put(&format!("/api/stays/{pid}"))
                .json(&json!({ "ccd_met": true }))
                .await
                .assert_status_ok();
            pid
        }
    };
}

fn uuid(pid: &str) -> Uuid {
    Uuid::parse_str(pid).expect("uuid")
}

fn contact_flag(stay_pid: Uuid) -> infection_flags::NewFlag<'static> {
    infection_flags::NewFlag {
        pid: Uuid::new_v4(),
        stay_pid,
        precaution: "contact",
        organism: None,
        status: "confirmed",
        requires_side_room: false,
        flagged_at: Utc::now().into(),
    }
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// Every change to a stay waits for a discharge in progress, then sees it.
async fn no_change_lands_on_a_stay_being_discharged() {
    request::<App, _, _>(|request, ctx| async move {
        let pool = two_connection_pool(&ctx.db).await;
        let (_ward, beds) = seed_ward!(&request, "inpatient", None, 7).await;
        let mut landed = Vec::new();
        for (n, (path, body)) in [
            ("discharge", json!({ "destination": "home" })),
            ("discharge-ready", json!({ "pathway": "p0" })),
            (
                "transfer",
                json!({ "to_bed_pid": beds[6], "reason": "capacity" }),
            ),
            (
                "red-green",
                json!({ "classification": "green", "delay_reasons": [] }),
            ),
            (
                "infection-flags",
                json!({ "precaution": "contact", "status": "confirmed" }),
            ),
            ("", json!({ "ccd": "fit" })),
        ]
        .into_iter()
        .enumerate()
        {
            let pid = admit!(&request, beds[n]).await;
            let stay = stays::Model::find_active(&pool, uuid(&pid)).await.unwrap();
            let mut first = pool.begin().await.unwrap();
            stays::Model::discharge(&mut *first, stay.id, Utc::now().into(), "care_home")
                .await
                .unwrap();
            let second = async {
                if path.is_empty() {
                    request.put(&format!("/api/stays/{pid}")).json(&body).await
                } else {
                    request
                        .post(&format!("/api/stays/{pid}/{path}"))
                        .json(&body)
                        .await
                }
            };
            let (second, ()) = tokio::join!(second, commit_once_blocked(&pool, first));
            let after = stays::Model::find_active(&pool, uuid(&pid)).await.unwrap();
            let refused = second.status_code() == 422 && second.text().contains("discharged");
            let untouched = after.status == "discharged"
                && after.bed_pid.is_none()
                && after.discharge_destination.as_deref() == Some("care_home");
            if !refused || !untouched {
                landed.push(format!("{path:?}: {}", second.status_code()));
            }
        }
        assert!(landed.is_empty(), "changed a discharged stay: {landed:?}");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// A discharge that waited for a transfer vacates the bed the patient is in
// now, not the one they left.
async fn a_discharge_after_a_transfer_vacates_the_new_bed() {
    request::<App, _, _>(|request, ctx| async move {
        let pool = two_connection_pool(&ctx.db).await;
        let (ward, beds) = seed_ward!(&request, "inpatient", None, 2).await;
        let pid = admit!(&request, beds[0]).await;
        let stay = stays::Model::find_active(&pool, uuid(&pid)).await.unwrap();

        let mut first = pool.begin().await.unwrap();
        stays::Model::set_location(&mut *first, stay.id, uuid(&ward), uuid(&beds[1]))
            .await
            .unwrap();
        for (bed, state) in [(&beds[0], "awaiting_clean"), (&beds[1], "occupied")] {
            let bed = beds::Model::lock_active(&mut *first, uuid(bed))
                .await
                .unwrap()
                .unwrap();
            let change = beds::StateChange {
                state,
                state_since: Utc::now().into(),
                deep_clean_required: false,
                closure_reason: None,
            };
            beds::Model::set_state(&mut *first, bed.id, &change)
                .await
                .unwrap();
        }
        let uri = format!("/api/stays/{pid}/discharge");
        let discharge = async {
            request
                .post(&uri)
                .json(&json!({ "destination": "home" }))
                .await
        };
        let (done, ()) = tokio::join!(discharge, commit_once_blocked(&pool, first));
        assert_eq!(done.status_code(), 200, "{}", done.text());
        for bed in &beds {
            let bed = beds::Model::find_active(&pool, uuid(bed)).await.unwrap();
            assert_eq!(bed.state, "awaiting_clean", "{}", bed.number);
        }
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// A flag raised while a discharge or transfer waits still counts: the
// vacated bed owes a deep clean, and an ordinary bed refuses the patient.
async fn a_flag_raised_during_a_move_still_counts() {
    request::<App, _, _>(|request, ctx| async move {
        let pool = two_connection_pool(&ctx.db).await;
        let (_ward, beds) = seed_ward!(&request, "inpatient", None, 3).await;
        for (bed, path, body, expected) in [
            (&beds[0], "discharge", json!({ "destination": "home" }), 200),
            (
                &beds[1],
                "transfer",
                json!({ "to_bed_pid": beds[2], "reason": "capacity" }),
                422,
            ),
        ] {
            let pid = admit!(&request, bed).await;
            let stay = stays::Model::find_active(&pool, uuid(&pid)).await.unwrap();
            let mut first = pool.begin().await.unwrap();
            // An empty update holds the stay as the flag endpoint does.
            stays::Model::update(&mut *first, stay.id, &stays::StayChanges::default())
                .await
                .unwrap();
            infection_flags::Model::insert(&mut *first, &contact_flag(stay.pid))
                .await
                .unwrap();
            let uri = format!("/api/stays/{pid}/{path}");
            let second = async { request.post(&uri).json(&body).await };
            let (second, ()) = tokio::join!(second, commit_once_blocked(&pool, first));
            assert_eq!(second.status_code(), expected, "{path}: {}", second.text());
        }
        let vacated = beds::Model::find_active(&pool, uuid(&beds[0]))
            .await
            .unwrap();
        assert_eq!(vacated.state, "awaiting_clean");
        assert!(vacated.deep_clean_required, "the flag was missed");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// A flag clears once, whichever of two clears commits first.
async fn a_flag_is_cleared_once() {
    request::<App, _, _>(|request, ctx| async move {
        let pool = two_connection_pool(&ctx.db).await;
        let (_ward, beds) = seed_ward!(&request, "inpatient", None, 1).await;
        let pid = admit!(&request, beds[0]).await;
        let stay = stays::Model::find_active(&pool, uuid(&pid)).await.unwrap();
        let flag = infection_flags::Model::insert(&pool, &contact_flag(stay.pid))
            .await
            .unwrap();
        let mut first = pool.begin().await.unwrap();
        stays::Model::update(&mut *first, stay.id, &stays::StayChanges::default())
            .await
            .unwrap();
        infection_flags::Model::clear(&mut *first, flag.id, Utc::now().into())
            .await
            .unwrap();
        let uri = format!("/api/stays/{pid}/infection-flags/{}/clear", flag.pid);
        let second = async { request.post(&uri).await };
        let (second, ()) = tokio::join!(second, commit_once_blocked(&pool, first));
        assert_eq!(second.status_code(), 422, "{}", second.text());
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// Two admissions of one person into two beds: the second waits, finds the
// first and is refused, however the person's UUID is spelled.
async fn two_admissions_of_one_person_give_one_stay() {
    request::<App, _, _>(|request, ctx| async move {
        let pool = two_connection_pool(&ctx.db).await;
        let (ward, beds) = seed_ward!(&request, "inpatient", None, 2).await;
        let person = Uuid::new_v4();
        let person_ref = format!("person:{person}");
        let mut first = pool.begin().await.unwrap();
        stays::Model::lock_person(&mut *first, person)
            .await
            .unwrap();
        let new = stays::NewStay {
            pid: Uuid::new_v4(),
            person_ref: &person_ref,
            display_name: "First Admission",
            status: "admitted",
            admitted_at: Utc::now().into(),
            source: "ed",
            ward_pid: Some(uuid(&ward)),
            bed_pid: Some(uuid(&beds[0])),
            home_location_note: None,
            named_nurse_ref: None,
            consultant_ref: None,
            edd: None,
            ccd: None,
            alerts: json!([]),
        };
        stays::Model::insert(&mut *first, &new).await.unwrap();
        let shouted = format!("person:{}", person.to_string().to_uppercase());
        let second = async {
            request
                .post("/api/stays")
                .json(&json!({
                    "person_ref": shouted, "display_name": "Second Admission",
                    "source": "ed", "bed_pid": beds[1],
                }))
                .await
        };
        let (second, ()) = tokio::join!(second, commit_once_blocked(&pool, first));
        assert_eq!(second.status_code(), 422, "{}", second.text());
        assert!(
            second.text().contains("already has an active stay"),
            "{}",
            second.text()
        );
        let bed = beds::Model::find_active(&pool, uuid(&beds[1]))
            .await
            .unwrap();
        assert_eq!(bed.state, "available", "the refused admission took no bed");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test -- --ignored`"]
// A bay cannot be deleted from under a bed being added to it.
async fn a_bay_gaining_a_bed_is_not_deleted() {
    request::<App, _, _>(|request, ctx| async move {
        let pool = two_connection_pool(&ctx.db).await;
        let (ward, _beds) = seed_ward!(&request, "inpatient", None, 0).await;
        let bay = bays::Model::active_in_ward(&pool, uuid(&ward))
            .await
            .unwrap()
            .remove(0);
        let mut first = pool.begin().await.unwrap();
        bays::Model::lock_active(&mut *first, bay.pid)
            .await
            .unwrap();
        let new = beds::NewBed {
            pid: Uuid::new_v4(),
            bay_pid: bay.pid,
            number: "1",
            state: "available",
            state_since: Utc::now().into(),
            isolation_capable: false,
            oxygen: false,
            bariatric: false,
            is_virtual: false,
        };
        beds::Model::insert(&mut *first, &new).await.unwrap();
        let uri = format!("/api/bays/{}", bay.pid);
        let deleted = async { request.delete(&uri).await };
        let (deleted, ()) = tokio::join!(deleted, commit_once_blocked(&pool, first));
        assert_eq!(deleted.status_code(), 422, "{}", deleted.text());
    })
    .await;
}
