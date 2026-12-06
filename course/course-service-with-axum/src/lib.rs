//! Course Service — schema.org/Course-aligned course-identity registry.
//!
//! Library entry-point. Re-exports the domain models and the
//! HTTP-layer plumbing so downstream callers (test harnesses, the
//! `course-service` binary, future gRPC stubs) can build a
//! [`api::rest::AppState`] without poking at internal modules.
//!
//! For the canonical behaviour reference, see [`../spec.md`](../spec.md).
//! For per-area detail (domain model, matching, REST surface, testing),
//! see the `agents/*` files under [`agents/`](../agents/).

// Always start with high quality coding conventions.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![warn(clippy::pedantic)]
// `assert!(x.is_empty())` reads better than `assert_eq!(x, [] as [T; 0])`.
#![allow(clippy::assert_is_empty)]

pub mod api;
pub mod app;
/// Request limits per client and a lockout after failed authentication.
pub mod client_limits;
/// Compliance controls: row-level integrity and keyed MACs.
pub mod compliance;
pub mod config;
/// The secret that signs page cursors.
pub mod cursor_key;
pub mod db;
pub mod error;
/// HL7 FHIR R5 **non-standard** `Basic` (`code = course`) representation:
/// resource wire types, DTO↔resource conversions, and search-parameter
/// parsing for the mounted `/fhir` endpoints. Non-standard because no FHIR R5
/// resource models an educational course (see the module docs).
pub mod fhir;
/// How the Fluvio connection is secured.
pub mod fluvio_connection;
pub mod matching;
/// Process-wide Prometheus metrics, served at `/metrics.prom`.
pub mod metrics;
pub mod models;
/// Outbox backlog and send-failure metrics.
pub mod outbox_metrics;
pub mod privacy;
/// Durable event bus **Phase 3** — the `course_outbox` relay worker
/// (drains unpublished rows to an [`relay::EventSink`], stamps
/// `published_at`, purges old rows). A no-op unless
/// `COURSE_EVENT_TRANSPORT=outbox` and `COURSE_EVENT_RELAY` are set.
pub mod relay;
pub mod search;
/// Durable per-replica search catch-up synchronization and lag metrics.
pub mod search_sync;
pub mod streaming;
/// Command-line tasks.
pub mod tasks;
pub mod validation;

/// Crate-wide [`enum@Error`] enum and [`Result`] alias, re-exported at the
/// crate root for convenient `course_service::{Error, Result}` use.
pub use error::{Error, Result};
