//! End-to-end proof of the privacy layer: the `mask` **obligation** on
//! `GET /api/cases/{pid}`, the always-masked view, and the audited GDPR
//! export.
//!
//! The interesting property is the obligation. With `CASE_REQUIRE_AUTH`
//! on and a policy that allows read but attaches `"obligations":
//! ["mask"]` for one class of caller, that caller gets the **redacted**
//! record from the ordinary endpoint — there is no second URL to know
//! about, and no way to ask for the unredacted form. The same caller's
//! export is redacted too, and says so in its envelope.
//!
//! Its **own test binary**, distinct from `tests/masking.rs` (the
//! SEC-G2/G3 **concealment** proof), because `require_auth` / `policy` /
//! `verifier` / `compliance::audit_reads` are process-wide `OnceLock`s:
//! a policy — or the read-audit flag — set here would otherwise leak
//! into (or be pre-empted by) that suite. Same pattern as the
//! organization and care-pathway services' `tests/masking.rs`.
//!
//! `#[ignore]`d — boots the app, so it needs PostgreSQL via
//! `config/test.yaml` / `DB_URL`. Run with
//! `cargo test --test export_masking -- --ignored`.
#![cfg(feature = "paseto")]

use axa_test::prelude::*;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use case_service::app::App;
use ed25519_dalek::SigningKey;
use rusty_paseto::core::{Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4};
use serde_json::{Value, json};
use serial_test::serial;
use sha2::{Digest, Sha256};

const SEED: [u8; 32] = [11; 32];
const ISSUER: &str = "authentication-service";
const AUDIENCE: &str = "main-x-service";

fn keys_and_kid() -> (Value, String) {
    let public = SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
    let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(public));
    let keys = json!({
        "keys": [{ "kty": "OKP", "crv": "Ed25519", "use": "sig",
                   "kid": kid, "x": URL_SAFE_NO_PAD.encode(public) }]
    });
    (keys, kid)
}

fn mint(kid: &str, attrs: &[(&str, &[&str])]) -> String {
    let attrs_map: serde_json::Map<String, Value> = attrs
        .iter()
        .map(|(k, vs)| {
            (
                (*k).to_string(),
                Value::Array(vs.iter().map(|v| Value::String((*v).to_string())).collect()),
            )
        })
        .collect();
    let iat: i64 = 1_700_000_000;
    let payload = json!({
        "sub": "11111111-1111-1111-1111-111111111111",
        "email": "alice@example.com", "name": "Alice",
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

fn auth_header(token: &str) -> (axum::http::HeaderName, axum::http::HeaderValue) {
    (
        axum::http::header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    )
}

/// The `mask` **obligation**: a caller the policy *allows* to read, but
/// only masked, gets the redacted record from the ordinary `GET
/// /{pid}` — there is no unredacted form to ask for at that URL — and
/// the same decision carries through to the GDPR export, which
/// declares itself partial. The always-masked `/masked` view needs no
/// policy at all.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --test export_masking -- --ignored`"]
async fn mask_obligation_redacts_reads_and_exports() {
    let (keys, kid) = keys_and_kid();
    // `dept=partner` may read, but only masked. Everyone else reads in
    // full by the default policy; `access=write` may create. Set
    // BEFORE the app boots — the auth `OnceLock`s read these on first
    // use.
    let policy = json!({
        "rules": [
            { "effect": "allow", "actions": ["read"],
              "when": { "dept": ["partner"] }, "obligations": ["mask"] },
            { "effect": "allow", "actions": ["read"],
              "when": { "dept": ["grouped"] }, "obligations": ["mask:contacts"] },
            { "effect": "allow", "actions": ["read"],
              "when": { "dept": ["malformed"] }, "obligations": ["mask:"] },
            { "effect": "allow", "actions": ["write"],
              "when": { "dept": ["redacting"] }, "obligations": ["mask"] },
            { "effect": "allow", "actions": ["destructive"], "when": { "access": ["admin"] } },
            { "effect": "allow", "actions": ["write"], "when": { "access": ["write"] } }
        ]
    });
    unsafe {
        std::env::set_var("CASE_REQUIRE_AUTH", "1");
        std::env::set_var("CASE_PASETO_KEYS", keys.to_string());
        std::env::set_var("CASE_ABAC_POLICY", policy.to_string());
        // So the export disclosures assertion below has rows to see.
        std::env::set_var("CASE_AUDIT_READS", "1");
        // Keep this binary's Tantivy index out of the working directory
        // and its boot rebuild out of the way (see tests/requests/mod.rs).
        std::env::set_var(
            "CASE_SEARCH_INDEX_PATH",
            std::env::temp_dir().join(format!("case-export-masking-index-{}", std::process::id())),
        );
        std::env::set_var("CASE_SEARCH_BOOT_REINDEX", "0");
    }

    request::<App, _, _>(|request, _ctx| async move {
        let (wk, wv) = auth_header(&mint(&kid, &[("access", &["write"])]));
        let created = request
            .post("/api/cases")
            .add_header(wk, wv)
            .json(&json!({
                "title": "Housing benefit appeal",
                "agency_id": "dwp",
                "case_number": "HB-2024-0007",
                "subjects": ["person:abc"],
                "identifiers": [{"scheme": "Docket", "value": "CV-2024-001234"}]
            }))
            .await;
        assert_eq!(created.status_code(), 200, "write caller can create");
        let body: Value = serde_json::from_str(&created.text()).unwrap();
        let pid = body["pid"].as_str().expect("pid").to_string();

        // An ordinary caller reads the record in full.
        let (ok_k, ok_v) = auth_header(&mint(&kid, &[]));
        let full: Value = serde_json::from_str(
            &request
                .get(&format!("/api/cases/{pid}"))
                .add_header(ok_k.clone(), ok_v.clone())
                .await
                .text(),
        )
        .unwrap();
        assert_eq!(full["subjects"][0], "person:abc");
        assert_eq!(full["case_number"], "HB-2024-0007");
        assert_eq!(full["identifiers"][0]["value"], "CV-2024-001234");

        // The masked caller reads the SAME url and gets the redacted
        // record — there is no unredacted form to ask for.
        let (m_k, m_v) = auth_header(&mint(&kid, &[("dept", &["partner"])]));
        let masked: Value = serde_json::from_str(
            &request
                .get(&format!("/api/cases/{pid}"))
                .add_header(m_k.clone(), m_v.clone())
                .await
                .text(),
        )
        .unwrap();
        assert!(
            masked["subjects"].as_array().unwrap().is_empty(),
            "involved parties must not survive masking"
        );
        assert!(masked["identifiers"].as_array().unwrap().is_empty());
        assert!(masked["case_number"].is_null());
        // The record stays recognisable, or masking has cost more than
        // it bought.
        assert_eq!(masked["title"], "Housing benefit appeal");

        // A group this service does not have, and a malformed one, mask
        // everything rather than nothing, on REST and on FHIR.
        for dept in ["grouped", "malformed"] {
            let (g_k, g_v) = auth_header(&mint(&kid, &[("dept", &[dept])]));
            let grouped: Value = serde_json::from_str(
                &request
                    .get(&format!("/api/cases/{pid}"))
                    .add_header(g_k.clone(), g_v.clone())
                    .await
                    .text(),
            )
            .unwrap();
            assert_eq!(grouped, masked, "{dept}");
            let fhir = request
                .get(&format!("/fhir/Task/{pid}"))
                .add_header(g_k, g_v)
                .await;
            assert_eq!(fhir.status_code(), 200, "{dept}");
            assert!(
                !fhir.text().contains("person:abc"),
                "{dept}: {}",
                fhir.text()
            );
        }

        // The export follows the same decision, and says which it is.
        let partial: Value = serde_json::from_str(
            &request
                .get(&format!("/api/cases/{pid}/export"))
                .add_header(m_k, m_v)
                .await
                .text(),
        )
        .unwrap();
        assert_eq!(partial["masked"], true);
        assert_eq!(partial["pid"], pid);
        assert!(partial["record"]["subjects"].as_array().unwrap().is_empty());

        let complete: Value = serde_json::from_str(
            &request
                .get(&format!("/api/cases/{pid}/export"))
                .add_header(ok_k.clone(), ok_v.clone())
                .await
                .text(),
        )
        .unwrap();
        assert_eq!(complete["masked"], false);
        assert_eq!(complete["record"]["subjects"][0], "person:abc");

        // Both exports are on the audit trail: extracting a case record
        // is itself a recordable event, whether or not it was masked.
        let audit: Value = serde_json::from_str(
            &request
                .get(&format!("/api/cases/{pid}/audit"))
                .add_header(ok_k.clone(), ok_v.clone())
                .await
                .text(),
        )
        .unwrap();
        let export_count = audit
            .as_array()
            .map(|rows| rows.iter().filter(|r| r["action"] == "export").count())
            .unwrap_or_default();
        assert_eq!(export_count, 2, "every export is audited: {audit}");

        // The audit trail and the merge history carry whole payloads, so
        // a caller who may read the case only masked gets their rows
        // without them; an ordinary caller still gets them.
        let mut retired = Vec::new();
        for title in ["Parking fine appeal", "Noise complaint"] {
            let (k, v) = auth_header(&mint(&kid, &[("access", &["write"])]));
            let created = request
                .post("/api/cases")
                .add_header(k, v)
                .json(&json!({ "title": title, "subjects": ["person:merged"] }))
                .await;
            let body: Value = serde_json::from_str(&created.text()).unwrap();
            retired.push(body["pid"].as_str().expect("pid").to_string());
        }
        let (a_k, a_v) = auth_header(&mint(&kid, &[("access", &["admin", "write"])]));
        let merged = request
            .post("/api/cases/merge")
            .add_header(a_k, a_v)
            .json(&json!({ "main_pid": retired[0], "duplicate_pid": retired[1] }))
            .await;
        assert_eq!(merged.status_code(), 200, "{}", merged.text());
        // The last url names the merged-away case: only a caller who may
        // delete reads that trail, and the mask still applies to it.
        for (url, column) in [
            (format!("/api/cases/{pid}/audit"), "snapshot"),
            ("/api/cases/audit/recent".to_string(), "snapshot"),
            ("/api/cases/merges/recent".to_string(), "transferred"),
            (format!("/api/cases/{}/audit", retired[1]), "snapshot"),
        ] {
            for dept in ["", "partner", "grouped", "malformed"] {
                let (k, v) = auth_header(&mint(&kid, &[("access", &["admin"]), ("dept", &[dept])]));
                let answer = request.get(&url).add_header(k, v).await;
                assert_eq!(answer.status_code(), 200, "{url} {dept}");
                let rows: Vec<Value> = serde_json::from_str(&answer.text()).unwrap();
                assert!(!rows.is_empty(), "{url} {dept}");
                let carrying = rows.iter().filter(|r| !r[column].is_null()).count();
                if dept.is_empty() {
                    assert!(carrying > 0, "{url} must still carry {column}");
                } else {
                    assert_eq!(carrying, 0, "{url} {dept}: {}", answer.text());
                }
            }
        }

        // A caller masked on the read, or on the write itself, may not
        // replace the case, over REST or FHIR: it would put the redacted
        // values over the real ones. The case is left as it was.
        let mut admitted = Vec::new();
        for dept in ["partner", "grouped", "malformed", "redacting"] {
            for path in ["/api/cases", "/fhir/Task"] {
                let (k, v) = auth_header(&mint(&kid, &[("dept", &[dept]), ("access", &["write"])]));
                let body = if path == "/api/cases" {
                    masked.clone()
                } else {
                    json!({ "resourceType": "Task", "status": "in-progress", "intent": "order",
                            "description": "Housing benefit appeal" })
                };
                let answer = request
                    .put(&format!("{path}/{pid}"))
                    .add_header(k, v)
                    .json(&body)
                    .await;
                let refused: Value = serde_json::from_str(&answer.text()).unwrap();
                let code = if path == "/api/cases" {
                    &refused["code"]
                } else {
                    &refused["issue"][0]["code"]
                };
                let stored: Value = serde_json::from_str(
                    &request
                        .get(&format!("/api/cases/{pid}"))
                        .add_header(ok_k.clone(), ok_v.clone())
                        .await
                        .text(),
                )
                .unwrap();
                if answer.status_code() != 403 || code != "forbidden" || stored != full {
                    admitted.push(format!("{dept} {path}: {} {refused}", answer.status_code()));
                }
            }
        }
        assert!(admitted.is_empty(), "{admitted:#?}");

        // An unmasked writer still may, and a masked caller may still delete.
        let (k, v) = auth_header(&mint(&kid, &[("access", &["write"])]));
        let answer = request
            .put(&format!("/api/cases/{pid}"))
            .add_header(k, v)
            .json(&full)
            .await;
        assert_eq!(answer.status_code(), 200, "{}", answer.text());
        let (k, v) = auth_header(&mint(&kid, &[("access", &["write"])]));
        let created: Value = request
            .post("/api/cases")
            .add_header(k, v)
            .json(&json!({ "title": "Parking permit" }))
            .await
            .json();
        let (k, v) = auth_header(&mint(
            &kid,
            &[("dept", &["partner"]), ("access", &["admin"])],
        ));
        let answer = request
            .delete(&format!("/api/cases/{}", created["pid"].as_str().unwrap()))
            .add_header(k, v)
            .await;
        assert_eq!(answer.status_code(), 200, "{}", answer.text());

        // The recent-events feed keeps the event and blanks its title for a
        // caller who may read the case only masked.
        for (dept, name) in [
            ("", "Housing benefit appeal"),
            ("partner", ""),
            ("grouped", ""),
            ("malformed", ""),
        ] {
            let (k, v) = auth_header(&mint(&kid, &[("dept", &[dept])]));
            let answer = request
                .get("/api/cases/events/recent")
                .add_header(k, v)
                .await;
            let events: Vec<Value> = serde_json::from_str(&answer.text()).unwrap();
            let event = events.iter().find(|e| e["pid"] == pid);
            assert_eq!(event.expect("the event is listed")["name"], name, "{dept}");
        }

        // The always-masked view needs no policy to produce the same
        // redaction for an ordinary caller.
        let view: Value = serde_json::from_str(
            &request
                .get(&format!("/api/cases/{pid}/masked"))
                .add_header(ok_k, ok_v)
                .await
                .text(),
        )
        .unwrap();
        assert!(view["subjects"].as_array().unwrap().is_empty());
        assert!(view["case_number"].is_null());

        // Match evidence on a masked candidate discloses no scheme: a
        // query with a different docket contradicts the stored case, and
        // a caller who may read it in full sees `identifier:docket`; the
        // masked caller gets the aggregate only, so it cannot learn that
        // the hidden case holds a docket (match-evidence.md; spec §8).
        let query = json!({
            "title": "Housing benefit appeal",
            "subjects": ["person:abc"],
            "identifiers": [{"scheme": "Docket", "value": "CV-2099-000001"}]
        });
        let (fw_k, fw_v) = auth_header(&mint(&kid, &[("access", &["write"])]));
        let full_hits: Value = serde_json::from_str(
            &request
                .post("/api/cases/check-duplicates")
                .add_header(fw_k, fw_v)
                .json(&query)
                .await
                .text(),
        )
        .unwrap();
        let full_hit = &full_hits[0];
        assert_eq!(
            full_hit["evidence"]["strength"], "contradicted",
            "{full_hits}"
        );
        assert_eq!(
            full_hit["evidence"]["contradictions"][0]["field"],
            "identifier:docket"
        );
        let (mw_k, mw_v) = auth_header(&mint(
            &kid,
            &[("dept", &["partner"]), ("access", &["write"])],
        ));
        let masked_hits = request
            .post("/api/cases/check-duplicates")
            .add_header(mw_k, mw_v)
            .json(&query)
            .await
            .text();
        let masked_hit = &serde_json::from_str::<Value>(&masked_hits).unwrap()[0];
        assert_eq!(
            masked_hit["evidence"]["strength"], "contradicted",
            "{masked_hits}"
        );
        assert!(
            masked_hit["evidence"]["contradictions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            masked_hit["evidence"]["components"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(!masked_hits.contains("docket"), "{masked_hits}");
        assert!(!masked_hits.contains("subjects"), "{masked_hits}");
    })
    .await;

    unsafe {
        std::env::remove_var("CASE_REQUIRE_AUTH");
        std::env::remove_var("CASE_ABAC_POLICY");
        std::env::remove_var("CASE_PASETO_KEYS");
        std::env::remove_var("CASE_AUDIT_READS");
    }
}
