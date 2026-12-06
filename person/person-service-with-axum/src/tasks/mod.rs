//! CLI tasks (axa extension point).

/// Physically delete artifacts of expired bulk jobs (SEC-B4 follow-up).
pub mod bulk_artifact_sweep;
/// Generate, check, or report the integrity MAC key.
pub mod integrity_key;
/// Re-MAC history under the current key after a rotation.
pub mod integrity_resign;
/// Report or apply configured record & audit retention rules (`NW-13`).
pub mod retention_sweep;
/// Rebuild the search index from the database.
pub mod search;
/// `seed_examples` — load `examples/data/persons.jsonl` for the tutorials.
pub mod seed_examples;
