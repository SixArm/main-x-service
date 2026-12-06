//! Worker Service — a federated worker-identity index.
//!
//! This crate is one member of the **Main X Index** family of identity
//! registries (person, worker, place, thing, event, course). It maintains a
//! centralized registry of *worker* identities (doctors, nurses, carers,
//! staff, employees, …) gathered from many source systems, and exposes the
//! machinery needed to keep that registry clean: matching, deduplication,
//! merging, search, validation, privacy controls, and a full audit trail.
//!
//! # What this library provides
//!
//! - **Domain models** ([`models`]) — the [`Worker`](models::Worker) record
//!   and its sub-objects (names, identifiers, identity documents, emergency
//!   contacts, organizations, consent, merge/review-queue records).
//! - **Matching** ([`matching`]) — probabilistic (weighted-fuzzy) and
//!   deterministic (rule-based) scorers, plus an [`adapter`](matching::adapter)
//!   that bridges service records into the canonical `worker-matcher` crate.
//! - **Search** ([`search`]) — full-text, fuzzy, and phonetic search backed by
//!   the embedded [Tantivy](https://github.com/quickwit-oss/tantivy) index.
//! - **Persistence** ([`db`]) — sqlx row structs, repositories, and an audit
//!   log repository for `PostgreSQL`, every statement a checked literal.
//! - **API surface** ([`api`]) — REST (Axum), FHIR R5, and a gRPC stub.
//! - **Cross-cutting concerns** — [`validation`], [`privacy`],
//!   [`streaming`] (event publishing), [`metrics`] (Prometheus),
//!   OTLP export through `axa::opentelemetry`, [`config`], and the crate-wide [`error`] types.
//!
//! # Crate layering
//!
//! The modules form a rough stack: the API layer ([`api`]) sits on top of the
//! business logic ([`matching`], [`search`], [`validation`], [`privacy`]),
//! which operates on the [`models`] and is persisted through [`db`]. Every
//! mutating operation also flows through [`streaming`] (events) and the audit
//! log. See `agents/architecture.md` for the full diagram.
//!
//! # Example
//!
//! Construct a worker and read its derived full name:
//!
//! ```
//! use worker_service::models::{Worker, HumanName, Gender};
//!
//! let name = HumanName {
//!     use_type: None,
//!     family: "Smith".into(),
//!     given: vec!["John".into()],
//!     prefix: vec![],
//!     suffix: vec![],
//! };
//! let worker = Worker::new(name, Gender::Male);
//! assert_eq!(worker.full_name(), "John Smith");
//! assert!(worker.active);
//! ```

// Always start with high quality coding conventions.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![warn(clippy::pedantic)]
// `assert!(x.is_empty())` reads better than `assert_eq!(x, [] as [T; 0])`.
#![allow(clippy::assert_is_empty)]

// Module declarations.
//
// Every top-level module is `pub` so the crate doubles as a reusable library:
// downstream callers can pull in just the matching engine, just the models,
// etc., without standing up the full service.

/// HTTP / RPC API layer: REST (Axum), FHIR R5, and a gRPC stub.
pub mod api;
/// axa application hooks (boot, routes, migrations).
pub mod app;
/// Async streaming bulk workforce export (`NW-14`).
pub mod bulk;
/// Request limits per client and a lockout after failed authentication.
pub mod client_limits;
/// Regulatory-compliance controls: the tamper-evident audit chain and
/// read/disclosure auditing, adopted from the care-pathway reference
/// implementation (`spec/compliance` §8.5 step 3).
pub mod compliance;
/// Configuration structs and environment loading.
pub mod config;
/// The secret that signs page cursors (`CURSOR_KEY`).
pub mod cursor_key;
/// PostgreSQL persistence: row structs, repositories, audit log, outbox.
pub mod db;
/// Crate-wide error type and `Result` alias.
pub mod error;
/// How the Fluvio connection is secured.
pub mod fluvio_connection;
/// Matching engine: probabilistic + deterministic scorers and the matcher adapter.
pub mod matching;
/// Prometheus metric definitions and text-exposition rendering.
pub mod metrics;
/// Domain models: the [`Worker`](models::Worker) record and its sub-objects.
pub mod models;
/// Outbox backlog and send-failure metrics.
pub mod outbox_metrics;
/// Privacy controls: field masking, consent checking, GDPR export.
pub mod privacy;
/// Durable event bus Phase 3: the outbox relay worker + retention purge.
pub mod relay;
/// Full-text search backed by Tantivy.
pub mod search;
/// Durable per-replica search catch-up synchronization and lag metrics.
pub mod search_sync;
/// Event streaming: producers and consumers for CRUD events.
pub mod streaming;
/// CLI tasks (axa extension point).
pub mod tasks;
/// A local TLS server for the key exchange tests.
#[cfg(test)]
mod tls_probe;
/// Data-quality validation and normalization.
pub mod validation;

// Re-exports: surface the most commonly used error types at the crate root so
// callers can write `worker_service::Result<T>` and `worker_service::Error`.
pub use error::{Error, Result};

#[cfg(test)]
mod tests {
    /// Smoke test: the crate's public [`Result`] alias is reachable and usable.
    #[test]
    fn test_module_imports() {
        // Verify key types are accessible
        let _: fn() -> crate::Result<()> = || Ok(());
    }
}
