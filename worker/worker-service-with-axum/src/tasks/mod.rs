//! CLI tasks (axa extension point).

/// Re-encrypt plaintext or rotated-key `worker_assessments` rows under the active key.
pub mod assessment_reencrypt;
/// Physically delete artifacts of expired bulk export jobs (`NW-14`, SEC-B4).
pub mod bulk_artifact_sweep;
/// Generate, check, or report the column data encryption key.
pub mod encryption_key;
/// Generate, check, or report the integrity MAC key.
pub mod integrity_key;
/// Re-MAC history under the current key after a rotation.
pub mod integrity_resign;
/// Report or apply configured record & audit retention rules (`NW-13`).
pub mod retention_sweep;
pub mod search;
