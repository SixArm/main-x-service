//! Authentication service — the Main X Index federation's central
//! single sign-on provider.
//!
//! An axa application that authenticates users via passwordless email
//! magic links and issues short-lived PASETO v4.public (Ed25519) access
//! tokens. Every other service verifies those tokens offline against the
//! public key set published at `/.well-known/paseto-keys` (see the
//! sibling `authentication-verifier` crate). There is no shared secret
//! and no per-request introspection.
//!
//! See `spec/index.md` for the living specification and `AGENTS.md` for
//! the working conventions.
#![warn(clippy::pedantic)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// axa `Hooks` boot: route registration, workers, seeding, truncation.
pub mod app;
/// Access-token `Claims` + the `AuthUser` extractor; with the default-on `paseto`
/// feature also PASETO v4.public issuance, verification and key-set publication.
pub mod auth;
/// Request limits per client and a lockout after failed authentication.
pub mod client_limits;
/// axa HTTP controllers (magic-link auth + paseto-keys endpoint).
/// Compliance controls: keyed integrity over the auth-event trail.
pub mod compliance;
pub mod controllers;
/// The `__Host-mxi_session` session cookie (build / clear / parse).
pub mod cookie;
/// CSRF synchroniser-token helpers (generation, constant-time compare,
/// and the `__Host-mxi_csrf` non-httpOnly delivery cookie).
pub mod csrf;
/// Static data loaders (axa `data/` convention).
pub mod data;
/// Password hashing and random strings.
pub mod hash;
/// Localised user-facing copy (magic-link email subject + bodies).
pub mod i18n;
/// axa app initializers.
pub mod initializers;
/// Whether this deployment accepts magic-link sign-in (`AUTH_MAGIC_LINK_ENABLED`).
pub mod magic_link;
/// Mailers (magic-link / welcome emails).
pub mod mailers;
/// Prometheus metrics registry + `/metrics.prom` rendering.
pub mod metrics;
/// The row types and every SQL statement the service runs.
pub mod models;
/// OIDC identity federation (EV-2): config + claim mapping. Compiled
/// only under the `oidc` Cargo feature — a deployment that never
/// federates pulls in no extra HTTP/JWT stack at all.
#[cfg(feature = "oidc")]
pub mod oidc;
/// Hand-written `OpenAPI` 3 document for the auth API.
pub mod openapi;
/// Postgres-backed per-email sliding-window rate limiter for magic-link issuance.
pub mod rate_limit;
/// Hash-at-rest of bearer-equivalent secrets (SEC-A9).
pub mod secret_hash;
/// Command-line tasks.
pub mod tasks;
/// A local TLS server for the key exchange tests.
#[cfg(test)]
mod tls_probe;
/// HTTP response view types.
pub mod views;
