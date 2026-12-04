//! Organization Service binary entry-point.
//!
//! Boots the service through axa's CLI: parses subcommands (`start`,
//! `db migrate`, …) and dispatches to the [`organization_service::app::App`]
//! hooks. The REST router is mounted by the app's `after_routes` hook;
//! see [`organization_service`] for the library surface and
//! `../spec/index.md` for the canonical behaviour reference.

// Always start with high quality coding conventions.
#![warn(clippy::pedantic)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

// When we build for MUSL static, use faster memory allocator.
#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use axa::cli;
use organization_service::app::App;

/// Parse the command line and run it.
///
/// # Errors
///
/// Returns the failure from [`App::run`].
#[tokio::main]
async fn main() -> axa::Result<()> {
    // Two TLS providers are compiled in (`sqlx` brings `ring`), so name the
    // default: `aws-lc-rs`, which offers the post-quantum hybrid first.
    // spec/post-quantum-cryptography/main-x-service.md
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    App::run(cli::parse(
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_DESCRIPTION"),
    ))
    .await
}
