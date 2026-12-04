//! The instance-layer round-trip: enrol on a template, the lifecycle
//! (hold / close / review cadence / urgency escalation), steps, care
//! team, and the derived caseload / overdue-reviews / cohort /
//! care-team-load views.

use axa_test::prelude::*;
use care_pathway_service::app::App;
use serde_json::{Value, json};
use serial_test::serial;

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
#[allow(clippy::too_many_lines)] // one seeded pathway, the whole instance surface
async fn instance_layer_round_trip() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        // A chronic-condition template (PrimaryCare).
        let template: Value = request
            .post("/api/care-pathways")
            .json(&json!({
                "name": "Type 2 diabetes management",
                "care_setting": "PrimaryCare",
                "condition_codes": [{"system": "Icd10", "code": "E11"}],
            }))
            .await
            .json();
        let pathway = template["pid"].as_str().unwrap().to_string();
        let subject = format!("person:{}", uuid::Uuid::new_v4());
        let worker = format!("worker:{}", uuid::Uuid::new_v4());

        // ── Enrol (bad subject refused, then valid with two steps).
        assert_eq!(
            request
                .post(&format!("/api/care-pathways/{pathway}/instances"))
                .json(&json!({ "subject_ref": "nobody" }))
                .await
                .status_code(),
            422,
            "subject must be a person URN"
        );
        let instance: Value = request
            .post(&format!("/api/care-pathways/{pathway}/instances"))
            .json(&json!({
                "subject_ref": subject,
                "next_review_on": "2020-01-01",
                "steps": ["HbA1c test", "Foot check"],
            }))
            .await
            .json();
        let i_pid = instance["pid"].as_str().unwrap().to_string();
        assert_eq!(instance["status"], "active");
        assert_eq!(instance["urgency"], "routine");

        // ── Steps: fetch, complete one.
        let detail: Value = request.get(&format!("/api/instances/{i_pid}")).await.json();
        assert_eq!(detail["steps"].as_array().unwrap().len(), 2);
        let step_pid = detail["steps"][0]["pid"].as_str().unwrap().to_string();
        let done: Value = request
            .post(&format!("/api/instances/{i_pid}/steps/{step_pid}/complete"))
            .await
            .json();
        assert_eq!(done["done"], true);
        assert!(done["done_on"].is_string());

        // ── Care team: add a GP; duplicate role refused.
        request
            .post(&format!("/api/instances/{i_pid}/team"))
            .json(&json!({ "member_ref": worker, "role": "gp" }))
            .await
            .assert_status_ok();
        assert_eq!(
            request
                .post(&format!("/api/instances/{i_pid}/team"))
                .json(&json!({ "member_ref": worker, "role": "gp" }))
                .await
                .status_code(),
            422,
            "duplicate (member, role) refused"
        );

        // ── Urgency escalation records an escalation event.
        request
            .post(&format!("/api/instances/{i_pid}/urgency"))
            .json(&json!({ "to": "urgent", "note": "hypo episode" }))
            .await
            .assert_status_ok();

        // ── Overdue reviews: next_review_on is 2020 ⇒ overdue.
        let overdue: Value = request.get("/api/instances/overdue-reviews").await.json();
        assert!(
            overdue["overdue"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["pid"] == json!(i_pid))
        );

        // ── Record a review ⇒ reschedules, drops off overdue.
        request
            .post(&format!("/api/instances/{i_pid}/review"))
            .json(&json!({ "next_review_on": "2099-01-01", "note": "stable" }))
            .await
            .assert_status_ok();
        let overdue: Value = request.get("/api/instances/overdue-reviews").await.json();
        assert!(
            !overdue["overdue"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["pid"] == json!(i_pid)),
            "no longer overdue"
        );

        // ── Caseload: one open, urgent, in PrimaryCare.
        let caseload: Value = request.get("/api/instances/caseload").await.json();
        assert_eq!(caseload["open"], 1);
        assert_eq!(caseload["by_setting"]["PrimaryCare"], 1);
        assert_eq!(caseload["by_urgency"]["urgent"], 1);
        assert_eq!(caseload["urgent_or_emergency"], 1);

        // ── Cohort on the pathway.
        let cohort: Value = request
            .get(&format!("/api/care-pathways/{pathway}/cohort"))
            .await
            .json();
        assert_eq!(cohort["instances"], 1);
        assert_eq!(cohort["by_status"]["active"], 1);
        assert_eq!(cohort["step_completion"]["done"], 1);
        assert_eq!(cohort["step_completion"]["total"], 2);

        // ── Care-team load: the GP carries one open instance.
        let load: Value = request.get("/api/instances/care-team-load").await.json();
        let member = load["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["member_ref"] == json!(worker))
            .expect("gp row")
            .clone();
        assert_eq!(member["open_instances"], 1);

        // ── Measures: numeric HbA1c reading, then a second lower.
        assert_eq!(
            request
                .post(&format!("/api/instances/{i_pid}/measures"))
                .json(&json!({ "name": "HbA1c" }))
                .await
                .status_code(),
            422,
            "a value is required"
        );
        request
            .post(&format!("/api/instances/{i_pid}/measures"))
            .json(
                &json!({ "name": "HbA1c", "value_numeric": 64.0, "unit": "mmol/mol",
                            "recorded_on": "2026-06-01" }),
            )
            .await
            .assert_status_ok();
        request
            .post(&format!("/api/instances/{i_pid}/measures"))
            .json(
                &json!({ "name": "HbA1c", "value_numeric": 52.0, "unit": "mmol/mol",
                            "recorded_on": "2026-07-01" }),
            )
            .await
            .assert_status_ok();
        let detail: Value = request.get(&format!("/api/instances/{i_pid}")).await.json();
        assert_eq!(detail["measures"].as_array().unwrap().len(), 2);

        // ── Lifecycle: hold → active → complete; then no review.
        request
            .post(&format!("/api/instances/{i_pid}/status"))
            .json(&json!({ "to": "on_hold" }))
            .await
            .assert_status_ok();
        assert_eq!(
            request
                .post(&format!("/api/instances/{i_pid}/status"))
                .json(&json!({ "to": "on_hold" }))
                .await
                .status_code(),
            422,
            "no self-loop"
        );
        // A bogus outcome is refused; a valid one is recorded at close.
        assert_eq!(
            request
                .post(&format!("/api/instances/{i_pid}/status"))
                .json(&json!({ "to": "completed", "outcome": "vibes" }))
                .await
                .status_code(),
            422,
            "unknown outcome refused"
        );
        let closed: Value = request
            .post(&format!("/api/instances/{i_pid}/status"))
            .json(&json!({ "to": "completed", "reason": "target met", "outcome": "improved" }))
            .await
            .json();
        assert!(closed["closed_on"].is_string());
        assert_eq!(closed["outcome"], "improved");
        assert_eq!(
            request
                .post(&format!("/api/instances/{i_pid}/status"))
                .json(&json!({ "to": "active" }))
                .await
                .status_code(),
            422,
            "completed is terminal"
        );
        assert_eq!(
            request
                .post(&format!("/api/instances/{i_pid}/review"))
                .json(&json!({ "next_review_on": "2099-06-01" }))
                .await
                .status_code(),
            422,
            "a closed instance is not reviewed"
        );
        // Caseload now empty.
        let caseload: Value = request.get("/api/instances/caseload").await.json();
        assert_eq!(caseload["open"], 0);

        // ── Outcomes: one closed instance, outcome improved; the
        // latest HbA1c (52) is the measure average.
        let outcomes: Value = request
            .get(&format!("/api/care-pathways/{pathway}/outcomes"))
            .await
            .json();
        assert_eq!(outcomes["closed_instances"], 1);
        assert_eq!(outcomes["outcome_distribution"]["improved"], 1);
        let hba1c = outcomes["measure_summary"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "HbA1c")
            .expect("HbA1c summary")
            .clone();
        assert_eq!(hba1c["instances_with_measure"], 1);
        assert!((hba1c["latest_value_average"].as_f64().unwrap() - 52.0).abs() < 1e-9);
    })
    .await;
}

/// Catalogued instruments (spec §13 T-15b): a measure naming one is a
/// range-checked total score with a derived `screen_positive`; a
/// free-named measure round-trips exactly as before; and the catalogue is
/// served as reference data.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn instrument_measures_are_range_checked_and_screened() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let template: Value = request
            .post("/api/care-pathways")
            .json(&json!({ "name": "Critical care recovery", "care_setting": "Inpatient" }))
            .await
            .json();
        let pathway = template["pid"].as_str().unwrap().to_string();
        let instance: Value = request
            .post(&format!("/api/care-pathways/{pathway}/instances"))
            .json(&json!({ "subject_ref": format!("person:{}", uuid::Uuid::new_v4()) }))
            .await
            .json();
        let i_pid = instance["pid"].as_str().unwrap().to_string();
        let url = format!("/api/instances/{i_pid}/measures");

        // IPAT at the threshold is a positive screen; the name defaults.
        let at: Value = request
            .post(&url)
            .json(&json!({ "instrument": "ipat", "value_numeric": 7 }))
            .await
            .json();
        assert_eq!(at["instrument"], "ipat", "{at}");
        assert_eq!(at["screen_positive"], true);
        assert!(at["name"].as_str().unwrap().contains("IPAT"), "{at}");

        // One below it is not.
        let below: Value = request
            .post(&url)
            .json(&json!({ "instrument": "ipat", "value_numeric": 6 }))
            .await
            .json();
        assert_eq!(below["screen_positive"], false);

        // An instrument with no defended threshold derives nothing.
        let ies: Value = request
            .post(&url)
            .json(&json!({ "instrument": "ies_r", "value_numeric": 80 }))
            .await
            .json();
        assert!(ies["screen_positive"].is_null(), "{ies}");

        // Refusals: out of range, no score, unknown instrument.
        for bad in [
            json!({ "instrument": "ipat", "value_numeric": 21 }),
            json!({ "instrument": "ipat", "value_numeric": -1 }),
            json!({ "instrument": "ipat", "value_text": "seven" }),
            json!({ "instrument": "no_such", "value_numeric": 1 }),
        ] {
            assert_eq!(
                request.post(&url).json(&bad).await.status_code(),
                422,
                "{bad}"
            );
        }

        // A free-named measure is untouched: no instrument, no screen.
        let free: Value = request
            .post(&url)
            .json(&json!({ "name": "nihss", "value_numeric": 4 }))
            .await
            .json();
        assert!(free["instrument"].is_null());
        assert!(free["screen_positive"].is_null());
        assert_eq!(
            request
                .post(&url)
                .json(&json!({ "name": " ", "value_numeric": 1 }))
                .await
                .status_code(),
            422,
            "a blank name with no instrument is still refused"
        );

        // The detail read carries the derived flag for each stored row.
        let detail: Value = request.get(&format!("/api/instances/{i_pid}")).await.json();
        let measures = detail["measures"].as_array().unwrap();
        assert_eq!(measures.len(), 4);
        let positives = measures
            .iter()
            .filter(|m| m["screen_positive"] == true)
            .count();
        assert_eq!(
            positives, 1,
            "only the IPAT 7 is a positive screen: {measures:?}"
        );

        // The catalogue is reference data, with a licence note on each.
        let catalogue: Value = request.get("/api/instances/instruments").await.json();
        let list = catalogue["instruments"].as_array().unwrap();
        assert!(list.iter().any(|i| i["id"] == "ipat"));
        assert!(
            list.iter()
                .all(|i| !i["licence_note"].as_str().unwrap_or("").is_empty())
        );
    })
    .await;
}

/// Screening reach (spec §13 T-15c): an unscreened instance is in the
/// denominator, and one small cell withholds reach and positive share
/// together.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn screening_reach_counts_the_unscreened_and_withholds_a_small_cell() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        // Enrol `total` people on a fresh pathway; the first `scored.len()`
        // get an IPAT score each.
        async fn cohort(
            request: &axa_test::TestServer,
            name: &str,
            total: usize,
            scored: &[u32],
        ) -> String {
            let template: Value = request
                .post("/api/care-pathways")
                .json(&json!({ "name": name, "care_setting": "Inpatient" }))
                .await
                .json();
            let pathway = template["pid"].as_str().unwrap().to_string();
            for n in 0..total {
                let instance: Value = request
                    .post(&format!("/api/care-pathways/{pathway}/instances"))
                    .json(&json!({ "subject_ref": format!("person:{}", uuid::Uuid::new_v4()) }))
                    .await
                    .json();
                if let Some(score) = scored.get(n) {
                    let pid = instance["pid"].as_str().unwrap();
                    let r = request
                        .post(&format!("/api/instances/{pid}/measures"))
                        .json(&json!({ "instrument": "ipat", "value_numeric": score }))
                        .await;
                    assert_eq!(r.status_code(), 200, "{}", r.text());
                }
            }
            pathway
        }

        // 20 enrolled; 12 screened (6 at the threshold, 6 below); 8 not.
        let scores: Vec<u32> = (0..12).map(|n| if n < 6 { 7 } else { 3 }).collect();
        let big = cohort(&request, "Screened widely", 20, &scores).await;
        let shown: Value = request
            .get(&format!(
                "/api/care-pathways/{big}/screening?instrument=ipat"
            ))
            .await
            .json();
        let figures = &shown["figures"];
        assert_eq!(figures["withheld"], false, "{shown}");
        assert_eq!(figures["denominator"]["enrolled"], 20, "{shown}");
        assert_eq!(figures["reach"]["screened"], 12);
        assert_eq!(
            figures["reach"]["unscreened"], 8,
            "the unscreened are counted"
        );
        assert_eq!(figures["positive"]["of_screened"], 12);
        assert_eq!(figures["positive"]["count"], 6);
        assert_eq!(shown["anchor"], "clock_start");
        assert!(shown["attrition"].is_array());

        // 8 enrolled, 1 screened: a small cell, so everything is withheld.
        let small = cohort(&request, "Screened barely", 8, &[9]).await;
        let held: Value = request
            .get(&format!(
                "/api/care-pathways/{small}/screening?instrument=ipat"
            ))
            .await
            .json();
        assert_eq!(held["figures"]["withheld"], true, "{held}");
        assert!(held["figures"].get("reach").is_none(), "{held}");
        assert!(held["figures"].get("positive").is_none(), "{held}");

        // The instrument is required and must be catalogued.
        for bad in [
            format!("/api/care-pathways/{big}/screening"),
            format!("/api/care-pathways/{big}/screening?instrument=nope"),
        ] {
            assert_eq!(request.get(&bad).await.status_code(), 422, "{bad}");
        }
    })
    .await;
}

/// Stepped-care tier (spec §13 T-15e): audited transitions record
/// `tier_stepped_up` / `tier_stepped_down` into `event_log`, caseload/cohort
/// views count `by_tier`, and terminal instances refuse further changes.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn stepped_care_tier_transitions_audit_caseload_and_event_log() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let tpl: Value = request
            .post("/api/care-pathways")
            .json(&json!({ "name": "Trauma Stepped Care", "care_setting": "Outpatient" }))
            .await
            .json();
        let pathway = tpl["pid"].as_str().unwrap().to_string();

        let enrolled: Value = request
            .post(&format!("/api/care-pathways/{pathway}/instances"))
            .json(&json!({
                "subject_ref": format!("person:{}", uuid::Uuid::new_v4()),
                "tier": "universal",
            }))
            .await
            .json();
        assert_eq!(enrolled["tier"], "universal");
        let pid = enrolled["pid"].as_str().unwrap().to_string();

        for to in ["targeted", "specialist", "targeted"] {
            let moved = request
                .post(&format!("/api/instances/{pid}/tier"))
                .json(&json!({ "to": to }))
                .await;
            moved.assert_status_ok();
            assert_eq!(moved.json::<Value>()["tier"], to);
        }

        let caseload: Value = request.get("/api/instances/caseload").await.json();
        assert!(
            caseload["by_tier"]["targeted"]
                .as_u64()
                .is_some_and(|n| n >= 1),
            "{caseload}"
        );
        let cohort: Value = request
            .get(&format!("/api/care-pathways/{pathway}/cohort"))
            .await
            .json();
        assert_eq!(cohort["by_tier"]["targeted"], 1);

        let audit: Value = request
            .get(&format!("/api/care-pathways/{pid}/audit"))
            .await
            .json();
        let tier_audits = audit
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["action"] == "instance_tier_changed")
            .count();
        assert_eq!(tier_audits, 3);

        let event_log = request
            .get(&format!("/api/care-pathways/{pathway}/export/event-log"))
            .await
            .text();
        assert!(event_log.contains("event:tier_stepped_up"), "{event_log}");
        assert!(event_log.contains("event:tier_stepped_down"), "{event_log}");

        // Close instance: further tier changes are refused with 422.
        request
            .post(&format!("/api/instances/{pid}/status"))
            .json(&json!({ "to": "completed", "outcome": "improved" }))
            .await
            .assert_status_ok();
        let closed_resp = request
            .post(&format!("/api/instances/{pid}/tier"))
            .json(&json!({ "to": "specialist" }))
            .await;
        assert_eq!(closed_resp.status_code(), 422);
    })
    .await;
}

/// Follow-up screening run chart (spec §13 T-15d): flags falling response
/// rate alongside falling positive share, suppresses small periods, always
/// labels `design = "uncontrolled_before_after"`, and never computes a
/// causal reduction.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test -- --ignored`"]
async fn screening_run_chart_flags_attrition_bias_suppresses_small_periods_and_labels_design() {
    super::isolate_search_index();
    request::<App, _, _>(|request, _ctx| async move {
        let tpl: Value = request
            .post("/api/care-pathways")
            .json(&json!({ "name": "Follow-up Cohort", "care_setting": "Outpatient" }))
            .await
            .json();
        let pathway = tpl["pid"].as_str().unwrap().to_string();

        // Month 1 (2026-01): 12 eligible, 12 measured (100% RR), 6 positive (50%).
        for i in 0..12 {
            let inst: Value = request
                .post(&format!("/api/care-pathways/{pathway}/instances"))
                .json(&json!({
                    "subject_ref": format!("person:{}", uuid::Uuid::new_v4()),
                    "enrolled_on": "2026-01-10",
                }))
                .await
                .json();
            let pid = inst["pid"].as_str().unwrap();
            request
                .post(&format!("/api/instances/{pid}/measures"))
                .json(&json!({ "name": "follow_up", "instrument": "phq9", "value_numeric": if i < 6 { 14 } else { 4 } }))
                .await
                .assert_status_ok();
        }
        // Month 2 (2026-02): small period (3 eligible -> suppressed).
        for _ in 0..3 {
            let inst: Value = request
                .post(&format!("/api/care-pathways/{pathway}/instances"))
                .json(&json!({
                    "subject_ref": format!("person:{}", uuid::Uuid::new_v4()),
                    "enrolled_on": "2026-02-10",
                }))
                .await
                .json();
            let pid = inst["pid"].as_str().unwrap();
            request
                .post(&format!("/api/instances/{pid}/measures"))
                .json(&json!({ "name": "follow_up", "instrument": "phq9", "value_numeric": 15 }))
                .await
                .assert_status_ok();
        }
        // Month 3 (2026-03): 25 eligible, 15 measured (60% RR), 5 positive (33.3% pos).
        for i in 0..25 {
            let inst: Value = request
                .post(&format!("/api/care-pathways/{pathway}/instances"))
                .json(&json!({
                    "subject_ref": format!("person:{}", uuid::Uuid::new_v4()),
                    "enrolled_on": "2026-03-10",
                }))
                .await
                .json();
            if i < 15 {
                let pid = inst["pid"].as_str().unwrap();
                request
                    .post(&format!("/api/instances/{pid}/measures"))
                    .json(&json!({ "name": "follow_up", "instrument": "phq9", "value_numeric": if i < 5 { 14 } else { 4 } }))
                    .await
                    .assert_status_ok();
            }
        }

        let resp = request
            .get(&format!(
                "/api/care-pathways/{pathway}/screening/run-chart?instrument=phq9&timepoint=follow_up&split_on=2026-03-01"
            ))
            .await;
        resp.assert_status_ok();
        let body: Value = resp.json();
        assert_eq!(body["design"], "uncontrolled_before_after");
        let periods = body["run_chart"]["periods"].as_array().unwrap();
        assert_eq!(periods.len(), 3);
        assert_eq!(periods[0]["suppressed"], false);
        assert_eq!(periods[1]["suppressed"], true);
        assert!(periods[1].get("eligible").is_none());
        assert_eq!(periods[2]["suppressed"], false);
        assert_eq!(periods[2]["attrition_bias_flag"], true);
        assert!(periods[2]["ucl"].as_f64().is_some());
        assert!(periods[2]["lcl"].as_f64().is_some());
        assert!(body["run_chart"]["center_line"].as_f64().is_some());
        assert_eq!(body["split"]["mode"], "enrolled_on");
        assert!(body["split"].get("reduction").is_none());
    })
    .await;
}
