//! Person Service
//!
//! A healthcare person identification and matching system built with Rust.
//!
//! This library provides:
//! - Person matcher algorithms (probabilistic and deterministic)
//! - Full-text search capabilities via Tantivy
//! - `RESTful` API via Axum
//! - HL7 FHIR R5 support
//! - gRPC API via Tonic
//! - `PostgreSQL` persistence via sqlx, every statement a checked literal
//! - Event streaming via Fluvio
//! - Data quality validation
//! - Privacy and data masking
//! - Record merging and deduplication
//! - Distributed tracing and observability via OpenTelemetry

// Always start with high quality coding conventions.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![warn(clippy::pedantic)]
// `assert!(x.is_empty())` reads better than `assert_eq!(x, [] as [T; 0])`.
#![allow(clippy::assert_is_empty)]

// Module declarations
/// REST, FHIR R5, and gRPC API layers plus the shared response helpers.
pub mod api;
/// axa application hooks (boot, routes, migrations).
pub mod app;
/// Bulk import/export — async `bg_pg` jobs, JSONL codec, artifact store.
pub mod bulk;
/// Configuration structs and environment/`.env` loading.
/// Request limits per client and a lockout after failed authentication.
pub mod client_limits;
/// Regulatory-compliance controls: the tamper-evident audit chain,
/// adopted from the care-pathway reference implementation
/// (`spec/compliance` §8.5 step 3).
pub mod compliance;
pub mod config;
/// The secret that signs page cursors (`CURSOR_KEY`).
pub mod cursor_key;
/// PostgreSQL persistence: row structs, repositories, audit log, outbox.
pub mod db;
/// Crate-wide [`Error`](enum@crate::Error) enum and [`Result`] alias.
pub mod error;
/// How the Fluvio connection is secured.
pub mod fluvio_connection;
/// Probabilistic and deterministic person matching engines.
pub mod matching;
/// Prometheus metric definitions and the text-exposition surface.
pub mod metrics;
/// Domain models (Person, Identifier, Organization, Consent, …).
pub mod models;
/// Outbox backlog and send-failure metrics.
pub mod outbox_metrics;
/// Data masking, GDPR export, and consent checking.
pub mod privacy;
/// Durable event bus **Phase 3**: the outbox relay loop + retention purge.
pub mod relay;
/// Tantivy full-text search engine and index.
pub mod search;
/// Durable per-replica search catch-up synchronization and lag metrics.
pub mod search_sync;
/// Event streaming (PersonEvent, producers, consumers).
pub mod streaming;
/// CLI tasks (axa extension point).
pub mod tasks;
/// A local TLS server for the key exchange tests.
#[cfg(test)]
mod tls_probe;
/// Data-quality validation, normalization, and standardization.
pub mod validation;

// Re-exports
pub use error::{Error, Result};

/// Smoke tests for the crate's public surface.
#[cfg(test)]
mod tests {
    /// Verify key public types/aliases are reachable from the crate root.
    #[test]
    fn test_module_imports() {
        // Verify key types are accessible
        let _: fn() -> crate::Result<()> = || Ok(());
    }
}
