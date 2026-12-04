//! `patient-flow-service` binary entrypoint — boots the axa CLI,
//! wiring the `App` hooks and the database migrator. See the crate
//! library docs for the service overview.

#![warn(clippy::pedantic)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use axa::cli;
use patient_flow_service::app::App;

/// Parse the command line and run it.
///
/// # Errors
///
/// Returns the failure from [`App::run`].
#[tokio::main]
async fn main() -> axa::Result<()> {
    // Name the TLS default: `aws-lc-rs`, which offers the post-quantum hybrid
    // first. spec/post-quantum-cryptography/main-x-service.md
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    App::run(cli::parse(
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_DESCRIPTION"),
    ))
    .await
}
