//! Command-line entry point. See [`axa::cli::Cli`] for the commands:
//! `start` runs the service, `db` manages the database, and `task` runs a
//! named task.

// SEC-I3: the server binary has no reason to reach for `unsafe`; forbid it
// so the binary target matches the crate's `src/lib.rs`.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![warn(clippy::pedantic)]

use axa::cli;
use case_folder_service_with_rust::app;

/// Parse the command line and run it.
///
/// # Errors
///
/// Returns the failure from [`app::run`].
#[tokio::main]
async fn main() -> axa::Result<()> {
    // Name the TLS default: `aws-lc-rs`, which offers the post-quantum hybrid
    // first. spec/post-quantum-cryptography/main-x-service.md
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    app::run(cli::parse(
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_DESCRIPTION"),
    ))
    .await
}
