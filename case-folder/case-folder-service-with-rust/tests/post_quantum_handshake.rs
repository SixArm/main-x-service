//! What this crate's HTTP client actually negotiates
//! (`spec/post-quantum-cryptography`): a local TLS server records the key
//! exchange group of the real client's handshake.

use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{NamedGroup, ServerConfig, ServerConnection};

/// A server that accepts the hybrid and the classical groups, so the client's
/// offer decides. Returns its port and the group of the first connection.
fn recording_server() -> (u16, JoinHandle<Option<NamedGroup>>) {
    let pair = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("cert");
    let cert = CertificateDer::from(pair.cert.der().to_vec());
    let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(pair.signing_key.serialize_der()));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .expect("server config");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let handle = std::thread::spawn(move || negotiated(accept(&listener), Arc::new(config)));
    (port, handle)
}

/// The first connection, or a failed test: a client that never connects must
/// not hang it.
fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).expect("non-blocking");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).expect("blocking");
                return stream;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("no client connected: {e}"),
        }
    }
}

/// Drive the handshake until it ends. The client refuses the throwaway
/// certificate, which happens after the group is chosen.
fn negotiated(mut stream: TcpStream, config: Arc<ServerConfig>) -> Option<NamedGroup> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let mut connection = ServerConnection::new(config).expect("connection");
    while connection.is_handshaking() {
        if connection.complete_io(&mut stream).is_err() {
            break;
        }
    }
    connection
        .negotiated_key_exchange_group()
        .map(|group| group.name())
}

#[tokio::test]
async fn the_http_client_negotiates_the_post_quantum_hybrid() {
    let (port, server) = recording_server();
    let client = case_folder_service_with_rust::tls::client_builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client");

    let sent = client
        .get(format!("https://localhost:{port}/"))
        .send()
        .await;

    assert!(sent.is_err(), "the certificate is not trusted");
    assert_eq!(
        server.join().expect("server"),
        Some(NamedGroup::X25519MLKEM768)
    );
}
