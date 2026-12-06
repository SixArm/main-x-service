//! Thing Service — a generic registry for arbitrary discrete objects.
//!
//! `thing-service` is the most general entity in the Main X Index family of
//! crates. A *thing* is anything that does not fit one of the more
//! opinionated sibling crates (`person`, `worker`, `event`): a book, a
//! paper, a digital asset, a device, a product, a piece of software. The
//! domain model is mapped one-to-one onto
//! [schema.org/Thing](https://schema.org/Thing).
//!
//! # Crate layout
//!
//! The library is organized into five top-level modules, each a thin,
//! dependency-light layer that can be used on its own:
//!
//! - [`models`] — the [`Thing`](models::thing::Thing) domain entity and its
//!   supporting value objects ([`ThingIdentifier`](models::identifier::ThingIdentifier),
//!   [`Consent`](models::consent::Consent)).
//! - [`matching`] — pairwise record-comparison algorithms (name, identifier,
//!   description, URL, phonetic) plus the weighted
//!   [`compute_match`](matching::scoring::compute_match) scorer and the
//!   adapter to the canonical `thing-matcher` crate.
//! - [`metrics`] — process-wide Prometheus counters and histograms.
//! - [`validation`] — required-field, URL-format, and identifier-format
//!   checks plus in-place normalization.
//! - [`privacy`] — per-field masking and GDPR data export.
//!
//! # Examples
//!
//! Construct, validate, and match a [`Thing`](models::thing::Thing):
//!
//! ```
//! use thing_service::models::thing::Thing;
//! use thing_service::matching::scoring::{compute_match, MatchWeights};
//! use thing_service::validation::validate_thing;
//!
//! let a = Thing::new("Pride and Prejudice");
//! let b = Thing::new("Prde and Prejudice"); // typo
//!
//! // A fresh thing with a non-empty name is valid.
//! assert!(validate_thing(&a).is_empty());
//!
//! // A close name produces a high probabilistic score.
//! let result = compute_match(&a, &b, &MatchWeights::default());
//! assert!(result.score > 0.85);
//! ```

// Always start with high quality coding conventions.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![warn(clippy::pedantic)]
// `assert!(x.is_empty())` reads better than `assert_eq!(x, [] as [T; 0])`.
#![allow(clippy::assert_is_empty)]

/// REST API surface and the shared response helpers.
pub mod api;
/// axa application hooks (boot, routes, migrations).
pub mod app;
/// Request limits per client and a lockout after failed authentication.
pub mod client_limits;
/// PostgreSQL persistence: connection pool, repository, audit log.
/// Compliance controls: row-level integrity and keyed MACs.
pub mod compliance;
/// Service configuration loaded from the environment.
pub mod config;
/// axa-idiomatic controllers (the mounted HL7 FHIR R5 surface).
pub mod controllers;
/// The secret that signs page cursors (`CURSOR_KEY`).
pub mod cursor_key;
pub mod db;
/// Crate-level error type and result alias.
pub mod error;
/// HL7 FHIR R5 interop: `Device` resource + envelope wire types, DTO ⇄
/// resource conversions, and search-parameter parsing for the mounted
/// `/fhir` endpoints.
pub mod fhir;
/// How the Fluvio connection is secured.
pub mod fluvio_connection;
/// Matching engine: per-component similarity functions, the weighted
/// scorer, and the adapter to the canonical `thing-matcher` crate.
pub mod matching;
/// Prometheus metric registry and handles for the service.
pub mod metrics;
/// Domain models: the [`Thing`](models::thing::Thing) entity and its
/// supporting value objects.
pub mod models;
/// Outbox backlog and send-failure metrics.
pub mod outbox_metrics;
/// Privacy controls: per-field masking and GDPR export.
pub mod privacy;
/// Durable event bus **Phase 3** relay: drains the `event_outbox` to an
/// [`EventSink`](relay::EventSink), acks published rows, and purges old
/// ones. Off unless the `outbox` transport and `THING_EVENT_RELAY` are set.
pub mod relay;
/// Tantivy-backed full-text search engine.
pub mod search;
/// Durable per-replica search catch-up synchronization and lag metrics.
pub mod search_sync;
/// Event-streaming publisher for CRUD/merge operations.
pub mod streaming;
/// Command-line tasks.
pub mod tasks;
/// Data-quality validation and in-place normalization.
pub mod validation;

pub use error::{Error, Result};
