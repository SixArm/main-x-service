//! The producers' events, as their own code serializes them, decode here
//! (AUD-G11). Each fixture under `tests/fixtures/producers/` is checked by a
//! unit test in the service that emits it.

use link_graph_service::events::{DecodedEnvelope, DecodedPayload, Envelope};

const PRODUCERS: [&str; 4] = ["person", "worker", "case", "care-pathway"];

fn decode(name: &str) -> (Envelope, DecodedPayload) {
    let path = format!(
        "{}/tests/fixtures/producers/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let envelope: Envelope =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: envelope: {e}"));
    let decoded =
        DecodedEnvelope::parse(envelope.clone()).unwrap_or_else(|e| panic!("{name}: payload: {e}"));
    (envelope, decoded.payload)
}

#[test]
fn every_producers_link_events_decode() {
    for producer in PRODUCERS {
        let (_, payload) = decode(&format!("{producer}-linked"));
        let DecodedPayload::Linked(linked) = payload else {
            panic!("{producer}: not a linked payload: {payload:?}");
        };
        assert!(
            linked
                .edge_kind
                .permits(linked.from_ref.entity_type, linked.to_ref.entity_type),
            "{producer}: the registry refuses this edge"
        );
        let (_, payload) = decode(&format!("{producer}-unlinked"));
        let DecodedPayload::Unlinked(unlinked) = payload else {
            panic!("{producer}: not an unlinked payload: {payload:?}");
        };
        assert_eq!(unlinked.edge_id, linked.edge_id, "{producer}");
    }
}

#[test]
fn every_producers_merge_names_the_retired_record() {
    for producer in PRODUCERS.into_iter().chain(["organization"]) {
        let (envelope, payload) = decode(&format!("{producer}-merged"));
        let DecodedPayload::Merged { merged_from } = payload else {
            panic!("{producer}: not a merge: {payload:?}");
        };
        assert_ne!(merged_from, envelope.pid, "{producer}");
    }
}
