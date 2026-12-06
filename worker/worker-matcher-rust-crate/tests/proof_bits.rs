//! An unusable evidence bar never makes a pair `Proven` (AUD-G3).

use worker_matcher::{MatchConfig, MatchStrength, MatchingEngine, Worker};

/// Bars no evidence can sensibly be measured against.
const BAD: [f64; 5] = [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];

#[test]
fn a_bad_bar_set_in_code_proves_nothing() {
    let record = Worker::builder()
        .given_name("Alexandra")
        .family_name("Okafor")
        .build();
    for bad in BAD {
        let config = MatchConfig {
            proof_bits: bad,
            ..MatchConfig::default()
        };
        let result = MatchingEngine::new(config).match_workers(&record, &record.clone());
        assert_ne!(
            result.evidence.strength,
            MatchStrength::Proven,
            "proof_bits {bad}"
        );
    }
}

#[test]
fn a_bad_bar_in_serialized_config_is_refused() {
    let good = serde_json::to_value(MatchConfig::default()).expect("serialize");
    assert!(serde_json::from_value::<MatchConfig>(good.clone()).is_ok());
    for bad in [0.0, -1.0] {
        let mut config = good.clone();
        config["proof_bits"] = serde_json::json!(bad);
        assert!(
            serde_json::from_value::<MatchConfig>(config).is_err(),
            "proof_bits {bad}"
        );
    }
}
