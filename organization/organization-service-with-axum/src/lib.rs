//! Organization Service — schema.org/Organization-aligned identity registry.
//!
//! Library entry-point for an axa service that stores and matches
//! organization records. The API DTO **is**
//! [`organization_matcher::Organization`]: the service persists it
//! verbatim as JSONB and matches with the same type, so there is no
//! separate model to drift.
//!
//! Re-exports the axa [`app::App`] hooks, the REST [`controllers`], the
//! sqlx [`models`] (every SQL statement the service runs), the hand-written [`openapi`] document, and the
//! in-memory [`streaming`] event buffer. For the canonical behaviour
//! reference see [`../spec/index.md`](../spec/index.md); for per-area
//! detail see the `agents/*` files.

// Always start with high quality coding conventions.
#![warn(clippy::pedantic)]
// `assert!(x.is_empty())` reads better than `assert_eq!(x, [] as [T; 0])`.
#![allow(clippy::assert_is_empty)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// axa application hooks: route registration, boot, and test truncation.
pub mod app;
/// Bearer-token (RS256 JWT) verification extractors for the REST surface.
pub mod auth;
/// Async bulk import/export (BLK-5): job model, codecs (JSONL/CSV),
/// pipeline, artifact store, background worker, and REST handlers.
/// See `agents/share/bulk-import-export.md`.
pub mod bulk;
/// Request limits per client and a lockout after failed authentication.
pub mod client_limits;
/// Compliance controls: row-level integrity and keyed MACs.
pub mod compliance;
/// REST controllers: organization CRUD, matching, audit, and the docs endpoints.
pub mod controllers;
/// The secret that signs page cursors (`CURSOR_KEY`).
pub mod cursor_key;

/// HL7 FHIR R5 interop (`Organization` resource) — conversions, wire
/// types, and search-parameter parsing for the mounted `/fhir` endpoints.
pub mod fhir;
/// How the Fluvio connection is secured.
pub mod fluvio_connection;
/// Value frequencies for the matcher's match evidence
/// (`agents/share/match-evidence.md` §7): the counted name-share table.
pub mod frequencies;
/// Initializers (currently empty; reserved for app-startup wiring).
pub mod initializers;
/// Pure record-merge logic (fold a duplicate into a survivor).
pub mod merge;
/// Process-wide Prometheus metrics, served at `/metrics.prom`.
pub mod metrics;
/// Table rows and every SQL statement the service runs (sqlx `query!`
/// literals), plus the migrator.
pub mod models;
/// Hand-written OpenAPI 3 document served at `/api-docs/openapi.json`.
pub mod openapi;
/// Outbox backlog and send-failure metrics.
pub mod outbox_metrics;

/// Field masking + the GDPR right-of-access export.
pub mod privacy;
/// Durable event bus Phase 3: the outbox relay (drain → sink → mark
/// published) + retention purge. See `agents/share/event-bus.md`.
pub mod relay;
/// Tantivy full-text search: index schema, engine, and query surface.
pub mod search;
/// Per-replica search catch-up and lag metrics.
pub mod search_sync;
/// In-memory event stream published on every CRUD action.
pub mod streaming;
/// CLI tasks (`cargo run -- task <name>`).
pub mod tasks;
/// Field-level validation for incoming `Organization` payloads (→ `422`).
pub mod validation;
