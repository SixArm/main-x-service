//! Record-level ABAC decisions and masking across Patient Flow's
//! **operational layer** (spec `auth.md`, repo `tasks.md` TI-2).
//!
//! Covers ward/specialty scoping across stay lifecycle mutations, bed
//! requests, bed state transitions, ward handover audits, and entity
//! audit slices, plus corridor `mask` redaction (and masked-write
//! refusal).
//!
//! Its own test binary because `PATIENT_FLOW_REQUIRE_AUTH`, the policy,
//! and the key set are cached in process-wide `OnceLock`s.
//!
//! `#[ignore]`d: boots the app (needs PostgreSQL via `DB_URL`). Run with
//! `cargo test --test operational_authz -- --ignored`.

#![cfg(feature = "paseto")]

use axa_test::prelude::*;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use patient_flow_service::app::App;
use rusty_paseto::core::{Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4};
use serde_json::{Value, json};
use serial_test::serial;
use sha2::{Digest, Sha256};

const ISSUER: &str = "authentication-service";
const AUDIENCE: &str = "main-x-service";
/// Throwaway Ed25519 seed — mints test tokens only, never a secret.
const SEED: [u8; 32] = [8; 32];

fn keys_and_kid() -> (Value, String) {
    let public = SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
    let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(public));
    let keys = json!({
        "keys": [{ "kty": "OKP", "crv": "Ed25519", "use": "sig",
                   "kid": kid, "x": URL_SAFE_NO_PAD.encode(public) }]
    });
    (keys, kid)
}

fn sign_with_attrs(kid: &str, attrs: &[(&str, &[&str])]) -> String {
    let attrs_map: serde_json::Map<String, Value> = attrs
        .iter()
        .map(|(key, values)| ((*key).to_string(), json!(values)))
        .collect();
    let iat: i64 = 1_700_000_000;
    let payload = json!({
        "sub": "11111111-1111-1111-1111-111111111111",
        "email": "clinician@example.com", "name": "Test Clinician",
        "iss": ISSUER, "aud": AUDIENCE,
        "exp": iat + 10_000_000_000_i64, "iat": iat,
        "sid": "test-sid", "attrs": attrs_map,
    })
    .to_string();
    let keypair = SigningKey::from_bytes(&SEED).to_keypair_bytes();
    let key = Key::<64>::from(keypair);
    let private = PasetoAsymmetricPrivateKey::<V4, Public>::from(&key);
    let footer = format!(r#"{{"kid":"{kid}"}}"#);
    let mut builder = Paseto::<V4, Public>::builder();
    builder.set_payload(Payload::from(payload.as_str()));
    builder.set_footer(Footer::from(footer.as_str()));
    builder.try_sign(&private).expect("sign")
}

fn test_policy() -> String {
    json!({ "rules": [
        { "effect": "allow",
          "actions": ["read", "write", "delete", "destructive"],
          "when": { "svc": ["true"] } },
        { "effect": "deny",
          "actions": ["read", "write"],
          "when": { "dept": ["outsider"], "resource.specialty": ["mental_health"] } },
        { "effect": "allow",
          "actions": ["read", "write"],
          "when": { "dept": ["corridor"], "resource.specialty": ["mental_health"] },
          "obligations": ["mask"] },
        { "effect": "allow",
          "actions": ["read", "write"],
          "when": { "dept": ["corridor_group"], "resource.specialty": ["mental_health"] },
          "obligations": ["mask:identity"] },
        { "effect": "allow",
          "actions": ["read", "write"],
          "when": { "dept": ["corridor_blank"], "resource.specialty": ["mental_health"] },
          "obligations": ["mask:"] },
        { "effect": "allow",
          "actions": ["read", "destructive"],
          "when": { "dept": ["auditor"] },
          "obligations": ["mask:identity"] },
        { "effect": "allow",
          "actions": ["read", "write"],
          "when": { "dept": ["masked_everywhere"] },
          "obligations": ["mask"] },
        { "effect": "allow",
          "actions": ["delete"],
          "when": { "access": ["topology"] } },
        { "effect": "allow",
          "actions": ["write"],
          "when": { "access": ["write"] } }
    ] })
    .to_string()
}

struct SeededWard {
    ward: String,
    bay: String,
    bed_2: String,
    stay: String,
    person: String,
    flag: String,
    req: String,
}

async fn seed_specialty_ward(
    server: &TestServer,
    svc_header: &str,
    site_pid: &str,
    code: &str,
    specialty: &str,
) -> SeededWard {
    let ward: Value = server
        .post("/api/wards")
        .add_header("authorization", svc_header)
        .json(&json!({
            "site_pid": site_pid, "name": format!("Ward {code}"),
            "code": code, "kind": "inpatient", "specialty": specialty,
        }))
        .await
        .json();
    let ward_pid = ward["pid"].as_str().unwrap().to_string();
    let bay: Value = server
        .post("/api/bays")
        .add_header("authorization", svc_header)
        .json(&json!({
            "ward_pid": ward_pid, "name": format!("Bay {code}"),
            "sex_designation": "flexible",
        }))
        .await
        .json();
    let bay_pid = bay["pid"].as_str().unwrap();
    let mut beds = Vec::new();
    for n in 1..=2 {
        let bed: Value = server
            .post("/api/beds")
            .add_header("authorization", svc_header)
            .json(&json!({ "bay_pid": bay_pid, "number": format!("{code}-{n}") }))
            .await
            .json();
        beds.push(bed["pid"].as_str().unwrap().to_string());
    }

    let person = format!("person:{}", uuid::Uuid::new_v4());
    let stay_resp = server
        .post("/api/stays")
        .add_header("authorization", svc_header)
        .json(&json!({
            "person_ref": person,
            "display_name": format!("Patient {code}"),
            "source": "ed",
            "bed_pid": beds[0],
            "edd": "2026-12-10",
            "alerts": ["falls_risk"],
        }))
        .await;
    assert_eq!(stay_resp.status_code(), 200);
    let stay_pid = stay_resp.json::<Value>()["pid"]
        .as_str()
        .unwrap()
        .to_string();

    server
        .put(&format!("/api/stays/{stay_pid}"))
        .add_header("authorization", svc_header)
        .json(&json!({ "ccd_met": true }))
        .await
        .assert_status_ok();
    server
        .post(&format!("/api/stays/{stay_pid}/red-green"))
        .add_header("authorization", svc_header)
        .json(&json!({
            "classification": "green",
            "delay_reasons": [],
            "note": format!("Sensitive clinical note for {code}"),
        }))
        .await
        .assert_status_ok();
    let flag: Value = server
        .post(&format!("/api/stays/{stay_pid}/infection-flags"))
        .add_header("authorization", svc_header)
        .json(&json!({
            "precaution": "contact",
            "organism": "mrsa",
            "status": "confirmed",
        }))
        .await
        .json();
    let req: Value = server
        .post("/api/bed-requests")
        .add_header("authorization", svc_header)
        .json(&json!({
            "person_ref": format!("person:{}", uuid::Uuid::new_v4()),
            "origin": "ed",
            "target_ward_pid": ward_pid,
            "priority": "urgent",
        }))
        .await
        .json();

    SeededWard {
        ward: ward_pid,
        bay: bay_pid.to_string(),
        bed_2: beds[1].clone(),
        stay: stay_pid,
        person,
        flag: flag["pid"].as_str().unwrap().to_string(),
        req: req["pid"].as_str().unwrap().to_string(),
    }
}

async fn assert_outsider_denied_on_mental_health(
    server: &TestServer,
    outsider_header: &str,
    mh: &SeededWard,
    ortho: &SeededWard,
) {
    let since = "2020-01-01T00:00:00Z";
    for (label, path) in [
        ("whiteboard", format!("/api/whiteboard/{}", mh.ward)),
        ("stay detail", format!("/api/stays/{}", mh.stay)),
        (
            "stay timeline",
            format!("/api/stays/{}/time-analysis", mh.stay),
        ),
        ("locate", format!("/api/locate/{}", mh.person)),
        (
            "eligible beds",
            format!("/api/bed-requests/{}/eligible", mh.req),
        ),
        (
            "ward handover",
            format!("/api/audits?ward={}&since={since}", mh.ward),
        ),
        ("stay audit", format!("/api/audits/{}", mh.stay)),
        ("flag audit", format!("/api/audits/{}", mh.flag)),
    ] {
        assert_eq!(
            server
                .get(&path)
                .add_header("authorization", outsider_header)
                .await
                .status_code(),
            403,
            "outsider GET {label} ({path}) must be 403"
        );
    }

    assert_eq!(
        server
            .put(&format!("/api/stays/{}", mh.stay))
            .add_header("authorization", outsider_header)
            .json(&json!({ "ccd": "fit" }))
            .await
            .status_code(),
        403,
        "outsider PUT stay must be 403"
    );

    for (label, path, body) in [
        (
            "admit into mh bed",
            "/api/stays".to_string(),
            json!({ "person_ref": format!("person:{}", uuid::Uuid::new_v4()), "source": "ed", "bed_pid": mh.bed_2 }),
        ),
        (
            "transfer from mh stay",
            format!("/api/stays/{}/transfer", mh.stay),
            json!({ "to_bed_pid": ortho.bed_2, "reason": "clinical" }),
        ),
        (
            "transfer into mh bed",
            format!("/api/stays/{}/transfer", ortho.stay),
            json!({ "to_bed_pid": mh.bed_2, "reason": "clinical" }),
        ),
        (
            "discharge-ready mh stay",
            format!("/api/stays/{}/discharge-ready", mh.stay),
            json!({ "pathway": "p0" }),
        ),
        (
            "discharge mh stay",
            format!("/api/stays/{}/discharge", mh.stay),
            json!({ "destination": "home" }),
        ),
        (
            "red-green mh stay",
            format!("/api/stays/{}/red-green", mh.stay),
            json!({ "classification": "red", "delay_reasons": ["other"] }),
        ),
        (
            "add infection flag mh stay",
            format!("/api/stays/{}/infection-flags", mh.stay),
            json!({ "precaution": "droplet", "status": "suspected" }),
        ),
        (
            "clear infection flag mh stay",
            format!("/api/stays/{}/infection-flags/{}/clear", mh.stay, mh.flag),
            json!({}),
        ),
        (
            "create bed request for mh ward",
            "/api/bed-requests".to_string(),
            json!({ "person_ref": format!("person:{}", uuid::Uuid::new_v4()), "origin": "ed", "target_ward_pid": mh.ward, "priority": "routine" }),
        ),
        (
            "allocate mh bed request",
            format!("/api/bed-requests/{}/allocate", mh.req),
            json!({ "bed_pid": mh.bed_2 }),
        ),
        (
            "cancel mh bed request",
            format!("/api/bed-requests/{}/cancel", mh.req),
            json!({}),
        ),
        (
            "transition mh bed state",
            format!("/api/beds/{}/state", mh.bed_2),
            json!({ "transition": "close", "reason": "staffing" }),
        ),
    ] {
        assert_eq!(
            server
                .post(&path)
                .add_header("authorization", outsider_header)
                .json(&body)
                .await
                .status_code(),
            403,
            "outsider POST {label} ({path}) must be 403"
        );
    }
}

async fn assert_outsider_allowed_on_ortho_and_concealed_list(
    server: &TestServer,
    outsider_header: &str,
    mh: &SeededWard,
    ortho: &SeededWard,
) {
    let list = server
        .get("/api/bed-requests")
        .add_header("authorization", outsider_header)
        .await;
    assert_eq!(list.status_code(), 200);
    let items: Vec<Value> = list.json();
    assert!(items.iter().all(|r| r["pid"] != mh.req));
    assert!(items.iter().any(|r| r["pid"] == ortho.req));

    assert_eq!(
        server
            .get(&format!("/api/whiteboard/{}", ortho.ward))
            .add_header("authorization", outsider_header)
            .await
            .status_code(),
        200
    );
    assert_eq!(
        server
            .get(&format!("/api/stays/{}", ortho.stay))
            .add_header("authorization", outsider_header)
            .await
            .status_code(),
        200
    );
    assert_eq!(
        server
            .put(&format!("/api/stays/{}", ortho.stay))
            .add_header("authorization", outsider_header)
            .json(&json!({ "ccd": "medically fit" }))
            .await
            .status_code(),
        200
    );
    assert_eq!(
        server
            .post(&format!("/api/stays/{}/red-green", ortho.stay))
            .add_header("authorization", outsider_header)
            .json(&json!({ "classification": "green", "delay_reasons": [] }))
            .await
            .status_code(),
        200
    );
    assert_eq!(
        server
            .get(&format!(
                "/api/audits?ward={}&since=2020-01-01T00:00:00Z",
                ortho.ward
            ))
            .add_header("authorization", outsider_header)
            .await
            .status_code(),
        200
    );
    assert_eq!(
        server
            .post(&format!("/api/beds/{}/state", ortho.bed_2))
            .add_header("authorization", outsider_header)
            .json(&json!({ "transition": "close", "reason": "staffing" }))
            .await
            .status_code(),
        200
    );
}

async fn assert_corridor_masking_and_write_refusal(
    server: &TestServer,
    corridor_header: &str,
    mh: &SeededWard,
) {
    let wb = server
        .get(&format!("/api/whiteboard/{}", mh.ward))
        .add_header("authorization", corridor_header)
        .await;
    assert_eq!(wb.status_code(), 200);
    let board: Value = wb.json();
    assert_eq!(board["masked"], true);
    let occupied = board["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["state"] == "occupied")
        .unwrap();
    assert_eq!(occupied["display_name"], "\u{2022}\u{2022}\u{2022}");
    assert_eq!(occupied["alerts"], json!([]));
    assert_eq!(occupied["infection"][0]["precaution"], "contact");
    assert!(occupied["infection"][0]["organism"].is_null());

    let detail_resp = server
        .get(&format!("/api/stays/{}", mh.stay))
        .add_header("authorization", corridor_header)
        .await;
    assert_eq!(detail_resp.status_code(), 200);
    let detail: Value = detail_resp.json();
    assert_eq!(detail["stay"]["display_name"], "\u{2022}\u{2022}\u{2022}");
    assert_eq!(detail["stay"]["alerts"], json!([]));
    assert!(detail["red_green"][0]["note"].is_null());
    assert_eq!(detail["infection_flags"][0]["precaution"], "contact");
    assert!(detail["infection_flags"][0]["organism"].is_null());

    assert_eq!(
        server
            .put(&format!("/api/stays/{}", mh.stay))
            .add_header("authorization", corridor_header)
            .json(&json!({ "ccd": "masked write attempt" }))
            .await
            .status_code(),
        403,
        "masked caller must be refused operational write"
    );

    let place: Value = server
        .get(&format!("/api/locate/{}", mh.person))
        .add_header("authorization", corridor_header)
        .await
        .json();
    assert_eq!(place["display_name"], "\u{2022}\u{2022}\u{2022}");

    // The audit trail hides what the masked views hide, and no more.
    for path in [
        format!("/api/audits/{}", mh.flag),
        format!("/api/audits?ward={}&since=2020-01-01T00:00:00Z", mh.ward),
    ] {
        let trail = server
            .get(&path)
            .add_header("authorization", corridor_header)
            .await;
        assert_eq!(trail.status_code(), 200, "{path}");
        let rows: Vec<Value> = trail.json();
        let flagged = rows
            .iter()
            .find(|r| r["action"] == "infection_flagged")
            .expect("the flag's audit row");
        assert_eq!(flagged["snapshot"]["precaution"], "contact", "{path}");
        assert!(flagged["snapshot"]["organism"].is_null(), "{path}");
    }
}

/// The estate-wide feeds need the `destructive` allow, and honour its mask.
async fn assert_estate_feeds_are_gated_and_masked(
    server: &TestServer,
    svc_header: &str,
    outsider_header: &str,
    auditor_header: &str,
) {
    for (path, sensitive) in [
        ("/api/audits/recent", "mrsa"),
        ("/api/events/recent", "Patient MH1"),
    ] {
        let refused = server
            .get(path)
            .add_header("authorization", outsider_header)
            .await;
        assert_eq!(refused.status_code(), 403, "{path}");
        let full = server
            .get(path)
            .add_header("authorization", svc_header)
            .await;
        assert_eq!(full.status_code(), 200, "{path}");
        assert!(full.text().contains(sensitive), "{path}");
        let masked = server
            .get(path)
            .add_header("authorization", auditor_header)
            .await;
        assert_eq!(masked.status_code(), 200, "{path}");
        assert!(!masked.text().contains(sensitive), "{path}");
        assert!(masked.text().contains("infection_flagged"), "{path}");
    }
}

/// A caller the coarse guard lets delete still needs the record-level
/// write decision on the ward the bed, bay or ward belongs to.
async fn assert_topology_deletes_are_ward_scoped(
    server: &TestServer,
    kid: &str,
    mh: &SeededWard,
    ortho: &SeededWard,
) {
    let header = |dept: &str| {
        let attrs: &[(&str, &[&str])] = &[("dept", &[dept]), ("access", &["write", "topology"])];
        format!("Bearer {}", sign_with_attrs(kid, attrs))
    };
    for dept in ["outsider", "corridor", "corridor_group", "corridor_blank"] {
        for path in [
            format!("/api/beds/{}", mh.bed_2),
            format!("/api/bays/{}", mh.bay),
            format!("/api/wards/{}", mh.ward),
        ] {
            assert_eq!(
                server
                    .delete(&path)
                    .add_header("authorization", header(dept))
                    .await
                    .status_code(),
                403,
                "{dept} DELETE {path}"
            );
        }
    }
    assert_eq!(
        server
            .delete(&format!("/api/beds/{}", ortho.bed_2))
            .add_header("authorization", header("outsider"))
            .await
            .status_code(),
        200
    );
}

/// Creating or changing a ward, bay or bed takes the record-level write
/// decision on the ward it belongs to, and a ward that changes specialty
/// takes it on both. A refused change leaves nothing behind (UPD-2).
async fn assert_topology_writes_are_ward_scoped(
    server: &TestServer,
    svc_header: &str,
    outsider_header: &str,
    corridor_headers: &[String],
    site: &str,
    mh: &SeededWard,
    ortho: &SeededWard,
) {
    let new_ward = |code: &str, specialty: &str| {
        json!({ "site_pid": site, "name": code, "code": code,
                "kind": "inpatient", "specialty": specialty })
    };
    for header in corridor_headers
        .iter()
        .map(String::as_str)
        .chain([outsider_header])
    {
        for (method, path, body) in [
            (
                "POST",
                "/api/wards".to_string(),
                new_ward("MH2", " Mental_Health "),
            ),
            (
                "PUT",
                format!("/api/wards/{}", mh.ward),
                json!({ "escalation": true }),
            ),
            (
                "PUT",
                format!("/api/wards/{}", mh.ward),
                json!({ "specialty": "orthopaedics" }),
            ),
            (
                "PUT",
                format!("/api/wards/{}", ortho.ward),
                json!({ "specialty": "mental_health" }),
            ),
            (
                "POST",
                "/api/bays".to_string(),
                json!({ "ward_pid": mh.ward, "name": "Refused", "sex_designation": "flexible" }),
            ),
            (
                "PUT",
                format!("/api/bays/{}", mh.bay),
                json!({ "closed_to_admissions": true }),
            ),
            (
                "POST",
                "/api/beds".to_string(),
                json!({ "bay_pid": mh.bay, "number": "Refused" }),
            ),
        ] {
            let request = if method == "POST" {
                server.post(&path)
            } else {
                server.put(&path)
            };
            let answer = request
                .add_header("authorization", header)
                .json(&body)
                .await;
            assert_eq!(
                answer.status_code(),
                403,
                "{method} {path} {body}: {}",
                answer.text()
            );
        }
    }
    let wards: Vec<Value> = server
        .get("/api/wards")
        .add_header("authorization", svc_header)
        .await
        .json();
    assert!(wards.iter().all(|w| w["code"] != "MH2"), "{wards:?}");
    for (ward, specialty) in [(mh, "mental_health"), (ortho, "orthopaedics")] {
        let stored = wards.iter().find(|w| w["pid"] == ward.ward).unwrap();
        assert_eq!(stored["specialty"], specialty);
        assert_eq!(stored["escalation"], false);
    }

    // The same caller may do all of it on a ward the policy leaves open.
    let created = server
        .post("/api/wards")
        .add_header("authorization", outsider_header)
        .json(&new_ward("OR2", "orthopaedics"))
        .await;
    assert_eq!(created.status_code(), 200, "{}", created.text());
    let ward = created.json::<Value>()["pid"].as_str().unwrap().to_string();
    let bay = server
        .post("/api/bays")
        .add_header("authorization", outsider_header)
        .json(&json!({ "ward_pid": ward, "name": "Allowed", "sex_designation": "flexible" }))
        .await;
    assert_eq!(bay.status_code(), 200, "{}", bay.text());
    let bay = bay.json::<Value>()["pid"].as_str().unwrap().to_string();
    let bed = server
        .post("/api/beds")
        .add_header("authorization", outsider_header)
        .json(&json!({ "bay_pid": bay, "number": "Allowed" }))
        .await;
    assert_eq!(bed.status_code(), 200, "{}", bed.text());
    for (path, body) in [
        (
            format!("/api/wards/{ward}"),
            json!({ "specialty": "burns" }),
        ),
        (
            format!("/api/bays/{bay}"),
            json!({ "closed_to_admissions": true }),
        ),
    ] {
        let updated = server
            .put(&path)
            .add_header("authorization", outsider_header)
            .json(&body)
            .await;
        assert_eq!(updated.status_code(), 200, "{path}: {}", updated.text());
    }
}

/// A ward or bed is read, and offered for a request, only by a caller who
/// may read its ward (UPD-2). A masked caller may: neither names a patient.
async fn assert_topology_reads_are_ward_scoped(
    server: &TestServer,
    svc_header: &str,
    outsider_header: &str,
    corridor_header: &str,
    mh: &SeededWard,
    ortho: &SeededWard,
) {
    let get = async |path: String, header: &str| {
        server.get(&path).add_header("authorization", header).await
    };
    for path in [
        format!("/api/wards/{}", mh.ward),
        format!("/api/beds/{}", mh.bed_2),
    ] {
        assert_eq!(
            get(path.clone(), outsider_header).await.status_code(),
            403,
            "{path}"
        );
        assert_eq!(
            get(path.clone(), corridor_header).await.status_code(),
            200,
            "{path}"
        );
    }
    let wards: Vec<Value> = get("/api/wards".to_string(), outsider_header).await.json();
    assert!(wards.iter().all(|w| w["pid"] != mh.ward), "{wards:?}");
    assert!(wards.iter().any(|w| w["pid"] == ortho.ward), "{wards:?}");

    // The estate boards keep their site-wide counts and drop the ward's row.
    for path in ["/api/at-a-glance", "/api/capacity/metrics"] {
        let full: Value = get(path.to_string(), svc_header).await.json();
        let scoped: Value = get(path.to_string(), outsider_header).await.json();
        let has = |board: &Value, ward: &str| {
            let rows = board["wards"].as_array().unwrap();
            rows.iter().any(|row| row["ward_pid"] == ward)
        };
        assert!(has(&full, &mh.ward), "{path}: {full}");
        assert!(!has(&scoped, &mh.ward), "{path}: {scoped}");
        assert!(has(&scoped, &ortho.ward), "{path}: {scoped}");
        for tiles in ["site_tiles", "site"] {
            assert_eq!(full[tiles], scoped[tiles], "{path}");
        }
    }

    // A request that targets no ward could use a bed on either.
    let request: Value = server
        .post("/api/bed-requests")
        .add_header("authorization", svc_header)
        .json(&json!({
            "person_ref": format!("person:{}", uuid::Uuid::new_v4()),
            "origin": "ed", "priority": "routine",
        }))
        .await
        .json();
    let pid = request["pid"].as_str().unwrap();
    for (header, sees_mh) in [(svc_header, true), (outsider_header, false)] {
        let beds: Vec<Value> = get(format!("/api/bed-requests/{pid}/eligible"), header)
            .await
            .json();
        let offered = |bed: &str| beds.iter().any(|b| b["bed_pid"] == bed);
        assert!(offered(&ortho.bed_2), "{beds:?}");
        assert_eq!(offered(&mh.bed_2), sees_mh, "{beds:?}");
        // The board counts the beds that list would show.
        let board: Vec<Value> = get("/api/bed-requests".to_string(), header).await.json();
        let row = board.iter().find(|r| r["pid"] == pid).unwrap();
        assert_eq!(row["eligible_beds"], beds.len(), "{row}");
    }
}

/// A wall display's own identity is always masked, on a ward no rule masks
/// and with no `?masked=1`, and reads nothing but the whiteboard (AUD-G8).
async fn assert_kiosk_is_masked_without_asking(
    server: &TestServer,
    kiosk_header: &str,
    svc_header: &str,
    ward: &SeededWard,
) {
    let path = format!("/api/whiteboard/{}", ward.ward);
    let named: Value = server
        .get(&path)
        .add_header("authorization", svc_header)
        .await
        .json();
    assert_eq!(named["masked"], false, "the ward is not masked by policy");

    let resp = server
        .get(&path)
        .add_header("authorization", kiosk_header)
        .await;
    assert_eq!(resp.status_code(), 200, "{}", resp.text());
    assert!(!resp.text().contains("Patient OR1"), "{}", resp.text());
    assert!(!resp.text().contains("falls_risk"), "{}", resp.text());
    assert_eq!(resp.json::<Value>()["masked"], true);

    let wards = server
        .get("/api/wards")
        .add_header("authorization", kiosk_header)
        .await;
    assert_eq!(wards.status_code(), 403);
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL via DB_URL; run with `cargo test --test operational_authz -- --ignored`"]
async fn operational_layer_enforces_ward_specialty_and_masks_sensitive_detail() {
    let (keys, kid) = keys_and_kid();
    unsafe {
        std::env::set_var("PATIENT_FLOW_REQUIRE_AUTH", "1");
        std::env::set_var("PATIENT_FLOW_PASETO_KEYS", keys.to_string());
        std::env::set_var("PATIENT_FLOW_ABAC_POLICY", test_policy());
    }
    let svc_header = format!("Bearer {}", sign_with_attrs(&kid, &[("svc", &["true"])]));
    let outsider_header = format!(
        "Bearer {}",
        sign_with_attrs(&kid, &[("dept", &["outsider"]), ("access", &["write"])])
    );
    // One caller per spelling of the obligation: `mask`, `mask:identity`
    // and the malformed `mask:` all give the full mask.
    let corridor_headers = ["corridor", "corridor_group", "corridor_blank"].map(|dept| {
        format!(
            "Bearer {}",
            sign_with_attrs(&kid, &[("dept", &[dept]), ("access", &["write"])])
        )
    });
    let auditor_header = format!(
        "Bearer {}",
        sign_with_attrs(&kid, &[("dept", &["auditor"])])
    );
    let kiosk_header = format!(
        "Bearer {}",
        sign_with_attrs(&kid, &[("device", &["kiosk"])])
    );

    request::<App, _, _>(|server, _ctx| async move {
        let site: Value = server
            .post("/api/sites")
            .add_header("authorization", &svc_header)
            .json(&json!({ "name": "TI-2 Hospital" }))
            .await
            .json();
        let site_pid = site["pid"].as_str().unwrap();

        let mh = seed_specialty_ward(&server, &svc_header, site_pid, "MH1", "mental_health").await;
        let ortho =
            seed_specialty_ward(&server, &svc_header, site_pid, "OR1", "orthopaedics").await;

        assert_topology_reads_are_ward_scoped(
            &server,
            &svc_header,
            &outsider_header,
            &corridor_headers[0],
            &mh,
            &ortho,
        )
        .await;
        assert_topology_writes_are_ward_scoped(
            &server,
            &svc_header,
            &outsider_header,
            &corridor_headers,
            site_pid,
            &mh,
            &ortho,
        )
        .await;
        assert_outsider_denied_on_mental_health(&server, &outsider_header, &mh, &ortho).await;
        assert_outsider_allowed_on_ortho_and_concealed_list(&server, &outsider_header, &mh, &ortho)
            .await;
        assert_estate_feeds_are_gated_and_masked(
            &server,
            &svc_header,
            &outsider_header,
            &auditor_header,
        )
        .await;
        for corridor_header in &corridor_headers {
            assert_corridor_masking_and_write_refusal(&server, corridor_header, &mh).await;
        }
        assert_topology_deletes_are_ward_scoped(&server, &kid, &mh, &ortho).await;
        assert_kiosk_is_masked_without_asking(&server, &kiosk_header, &svc_header, &ortho).await;

        // A site has no ward, so only a caller masked everywhere is refused.
        let masked = sign_with_attrs(&kid, &[("dept", &["masked_everywhere"])]);
        let refused = server
            .post("/api/sites")
            .add_header("authorization", format!("Bearer {masked}"))
            .json(&json!({ "name": "Refused" }))
            .await;
        assert_eq!(refused.status_code(), 403, "{}", refused.text());
    })
    .await;
}
