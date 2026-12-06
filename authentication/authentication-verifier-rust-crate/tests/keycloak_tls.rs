//! The Keycloak client's TLS runs on `aws-lc-rs`, never `ring`: building a
//! verifier installs that provider as the process default, which the
//! client then uses. Its own test binary, so nothing else installs one first.
#![cfg(feature = "keycloak")]

use authentication_verifier::keycloak::{KeycloakSettings, KeycloakVerifier};
use rustls::NamedGroup;
use rustls::crypto::CryptoProvider;
use serde_json::json;

#[tokio::test]
async fn a_keycloak_verifier_uses_the_post_quantum_provider() {
    assert!(
        CryptoProvider::get_default().is_none(),
        "nothing installed yet"
    );
    let settings: KeycloakSettings = serde_json::from_value(json!({
        "url": "https://127.0.0.1:1",
        "realm": "mxi",
        "audiences": ["mxi-api"],
        "role_map": {},
    }))
    .unwrap();

    KeycloakVerifier::new(settings).expect("an https issuer builds");

    let provider = CryptoProvider::get_default().expect("a provider is installed");
    assert_eq!(provider.kx_groups[0].name(), NamedGroup::X25519MLKEM768);
}
