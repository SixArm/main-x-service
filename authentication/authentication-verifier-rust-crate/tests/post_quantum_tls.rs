//! Outbound TLS offers the post-quantum hybrid first
//! (`spec/post-quantum-cryptography`). Without the
//! `prefer-post-quantum` feature a handshake still succeeds, on a classical
//! group, so only a test notices.

#![cfg(feature = "fetch")]

#[test]
fn the_default_provider_prefers_the_post_quantum_hybrid() {
    // An `Err` means a provider is already installed, which is fine.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let provider = rustls::crypto::CryptoProvider::get_default().expect("a provider is installed");
    assert_eq!(
        provider.kx_groups[0].name(),
        rustls::NamedGroup::X25519MLKEM768
    );
}
