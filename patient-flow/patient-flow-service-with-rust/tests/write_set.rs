//! What the placement routes write (AUD-G11): a refused request changes no
//! row at all, and an accepted one writes the change, its transfer, its
//! audit rows and its outbox rows.
//!
//! Its own test binary because `PATIENT_FLOW_EVENT_TRANSPORT` is cached in a
//! process-wide `OnceLock`, so it must be set before the app boots.
//!
//! `#[ignore]`d: boots the app (needs PostgreSQL via `DB_URL`). Run with
//! `cargo test --test write_set -- --ignored`.

use axa_test::prelude::*;
use patient_flow_service::app::App;
use serde_json::{Value, json};
use serial_test::serial;
use sqlx::PgPool;

/// Every row of every table, as one digest per table.
const DIGESTS: [(&str, &str); 11] = [
    (
        "sites",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM sites t",
    ),
    (
        "wards",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM wards t",
    ),
    (
        "bays",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM bays t",
    ),
    (
        "beds",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM beds t",
    ),
    (
        "stays",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM stays t",
    ),
    (
        "transfers",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM transfers t",
    ),
    (
        "bed_requests",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM bed_requests t",
    ),
    (
        "red_green_days",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM red_green_days t",
    ),
    (
        "infection_flags",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM infection_flags t",
    ),
    (
        "audit_logs",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM audit_logs t",
    ),
    (
        "event_outbox",
        "SELECT coalesce(string_agg(t::text, '' ORDER BY t::text), '') FROM event_outbox t",
    ),
];

async fn snapshot(db: &PgPool) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    for (table, sql) in DIGESTS {
        let digest: String = sqlx::query_scalar(sql).fetch_one(db).await.expect(table);
        rows.push((table, digest));
    }
    rows
}

/// The tables that differ between two snapshots.
fn changed(
    before: &[(&'static str, String)],
    after: &[(&'static str, String)],
) -> Vec<&'static str> {
    before
        .iter()
        .zip(after)
        .filter(|(b, a)| b.1 != a.1)
        .map(|(b, _)| b.0)
        .collect()
}

async fn audit_actions(db: &PgPool, after: i64) -> Vec<String> {
    sqlx::query_scalar("SELECT action FROM audit_logs WHERE id > $1 ORDER BY action")
        .bind(after)
        .fetch_all(db)
        .await
        .expect("audit actions")
}

async fn outbox_kinds(db: &PgPool, after: i32) -> Vec<String> {
    sqlx::query_scalar("SELECT kind FROM event_outbox WHERE id > $1 ORDER BY kind")
        .bind(after)
        .fetch_all(db)
        .await
        .expect("outbox kinds")
}

async fn marks(db: &PgPool) -> (i64, i32) {
    let audit = sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM audit_logs")
        .fetch_one(db)
        .await
        .expect("audit mark");
    let outbox = sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM event_outbox")
        .fetch_one(db)
        .await
        .expect("outbox mark");
    (audit, outbox)
}

fn person() -> String {
    format!("person:{}", uuid::Uuid::new_v4())
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test --test write_set -- --ignored`"]
async fn refused_requests_write_nothing_and_accepted_ones_write_every_row() {
    // SAFETY: set before the app boots, in this binary's only test.
    unsafe {
        std::env::set_var("PATIENT_FLOW_EVENT_TRANSPORT", "outbox");
    }
    request::<App, _, _>(|request, ctx| async move {
        let post = |uri: String, body: Value| {
            let request = &request;
            async move { request.post(&uri).json(&body).await }
        };
        let id = |v: Value| v["pid"].as_str().expect("pid").to_string();
        let site = id(post("/api/sites".into(), json!({ "name": "Write Site" })).await.json());
        let ward = id(post(
            "/api/wards".into(),
            json!({ "site_pid": site, "name": "Ward W", "code": "WW", "kind": "inpatient" }),
        )
        .await
        .json());
        let bay = id(post(
            "/api/bays".into(),
            json!({ "ward_pid": ward, "name": "Bay W", "sex_designation": "flexible" }),
        )
        .await
        .json());
        let mut beds = Vec::new();
        for n in 1..=3 {
            let body = json!({ "bay_pid": bay, "number": format!("W-{n}") });
            beds.push(id(post("/api/beds".into(), body).await.json()));
        }
        let waiting = person();
        let asked = id(post(
            "/api/bed-requests".into(),
            json!({ "person_ref": waiting, "origin": "ed", "priority": "urgent" }),
        )
        .await
        .json());
        let admit = |who: &str, bed: &str| {
            json!({ "person_ref": who, "display_name": "Write Patient", "source": "ed", "bed_pid": bed })
        };

        // An accepted admission.
        let (audit, outbox) = marks(&ctx.db).await;
        let before = snapshot(&ctx.db).await;
        let resident = person();
        let stay = post("/api/stays".into(), admit(&resident, &beds[0])).await;
        assert_eq!(stay.status_code(), 200, "{}", stay.text());
        assert_eq!(
            changed(&before, &snapshot(&ctx.db).await),
            ["beds", "stays", "transfers", "audit_logs", "event_outbox"]
        );
        let wrote = ["bed_state_changed", "stay_admitted"];
        assert_eq!(audit_actions(&ctx.db, audit).await, wrote);
        assert_eq!(outbox_kinds(&ctx.db, outbox).await, wrote);
        let stay = id(stay.json());

        // An accepted allocation.
        let (audit, outbox) = marks(&ctx.db).await;
        let before = snapshot(&ctx.db).await;
        let allocate = format!("/api/bed-requests/{asked}/allocate");
        let done = post(allocate.clone(), json!({ "bed_pid": beds[1] })).await;
        assert_eq!(done.status_code(), 200, "{}", done.text());
        assert_eq!(
            changed(&before, &snapshot(&ctx.db).await),
            ["beds", "bed_requests", "audit_logs", "event_outbox"]
        );
        let wrote = ["bed_request_allocated", "bed_state_changed"];
        assert_eq!(audit_actions(&ctx.db, audit).await, wrote);
        assert_eq!(outbox_kinds(&ctx.db, outbox).await, wrote);

        // Refused requests, each leaving every table as it was.
        let mut other_request = admit(&person(), &beds[1]);
        other_request["bed_request_pid"] = json!(asked);
        let transfer = format!("/api/stays/{stay}/transfer");
        let refused = [
            ("admit to an occupied bed", "/api/stays".to_string(), admit(&person(), &beds[0])),
            ("admit to an unknown bed", "/api/stays".to_string(), admit(&person(), &uuid::Uuid::new_v4().to_string())),
            ("admit with a bad person ref", "/api/stays".to_string(), admit("nobody", &beds[2])),
            ("admit to a reserved bed with no request", "/api/stays".to_string(), admit(&person(), &beds[1])),
            ("admit on another person's request", "/api/stays".to_string(), other_request),
            ("allocate a request twice", allocate, json!({ "bed_pid": beds[2] })),
            ("transfer into another person's reserved bed", transfer, json!({ "to_bed_pid": beds[1], "reason": "capacity" })),
        ];
        for (why, uri, body) in refused {
            let before = snapshot(&ctx.db).await;
            let r = post(uri, body).await;
            assert!(matches!(r.status_code().as_u16(), 404 | 422), "{why}: {} {}", r.status_code(), r.text());
            assert_eq!(changed(&before, &snapshot(&ctx.db).await), Vec::<&str>::new(), "{why}");
        }
    })
    .await;
}
