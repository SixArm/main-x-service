//! `link-graph-service` — the **read-model aggregator** for cross-service
//! entity linking (the §4.3 read side of
//! `agents/share/cross-service-linking.md`).
//!
//! An axa backend service that consumes every entity's event stream
//! (plus the `linked` / `unlinked` events) and serves one queryable
//! cross-service graph (`neighbors` / `edges` / `single-view` /
//! freshness). It is **read-only to the world**: all its writes are
//! event-driven, folded in through the [`events::apply_event`] seam.
//!
//! The shared cross-service-linking contracts ([`EntityType`],
//! [`EntityRef`], the closed [`EdgeKind`] registry) are provided by the
//! sibling [`entity_ref`] crate and depended on here rather than
//! re-copied (spec §5.1 / §13 T-2/T-3 deviation).
//!
//! ## Modules
//!
//! - [`graph`] — pure, DB-free projection logic (canonicalisation,
//!   status lifecycle, single-view walk).
//! - [`events`] — event decode + the `apply_event` seam.
//! - [`models`] — row structs and every SQL statement the service runs
//!   (sqlx `query!` literals), plus the migrator.
//! - [`controllers`] — the read-only Axum controllers.
//! - [`responses`] — bare JSON successes and RFC 9457 problem errors.
//! - [`suggest`] — the cross-service `same_identity` suggestion
//!   comparator (LNK-4 / T-29; pure, DB-free, never consumes edges).
//! - [`app`] — axa `Hooks` wiring.
//!
//! See `spec/index.md` for the living specification.
//!
//! [`EntityType`]: entity_ref::EntityType
//! [`EntityRef`]: entity_ref::EntityRef
//! [`EdgeKind`]: entity_ref::EdgeKind

#![warn(clippy::pedantic)]
// `assert!(x.is_empty())` reads better than `assert_eq!(x, [] as [T; 0])`.
#![allow(clippy::assert_is_empty)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod app;
pub mod auth;
/// Request limits per client and a lockout after failed authentication.
pub mod client_limits;
/// Compliance controls: keyed integrity over the audit trail.
pub mod compliance;
pub mod consumer;
pub mod controllers;
pub mod events;
/// How the Fluvio connection is secured.
pub mod fluvio_connection;
pub mod graph;
pub mod metrics;
pub mod models;
pub mod openapi;
pub mod probe;
pub mod reconcile;
pub mod responses;
pub mod suggest;
pub mod tls;
