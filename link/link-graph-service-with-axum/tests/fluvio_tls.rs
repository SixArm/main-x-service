//! What the Fluvio client negotiates when TLS is configured
//! (`spec/post-quantum-cryptography`, repo `tasks.md` BUS-4): a local TLS
//! server records the key exchange group of the real client's handshake.

#![cfg(feature = "fluvio")]

use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{NamedGroup, ServerConfig, ServerConnection};

use link_graph_service::fluvio_connection::{Settings, client_config};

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

fn pem_files(dir: &std::path::Path) -> Settings {
    std::fs::create_dir_all(dir).expect("directory");
    let pair = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("cert");
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    std::fs::write(&cert, pair.cert.pem()).expect("write");
    std::fs::write(&key, pair.signing_key.serialize_pem()).expect("write");
    let cert = cert.display().to_string();
    Settings {
        domain: Some("localhost".to_owned()),
        // The test server's certificate is not this one, so the handshake
        // ends in a refusal, after the group has been chosen.
        ca_file: Some(cert.clone()),
        cert_file: Some(cert),
        key_file: Some(key.display().to_string()),
        allow_insecure: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fluvio_client_negotiates_the_post_quantum_hybrid() {
    let (port, server) = recording_server();
    let dir = std::env::temp_dir().join(format!("fluvio-tls-{}-{port}", std::process::id()));
    let endpoint = format!("localhost:{port}");
    let security = pem_files(&dir).security(&endpoint).expect("settings");

    let connected = tokio::time::timeout(
        Duration::from_secs(20),
        fluvio::Fluvio::connect_with_config(&client_config(&endpoint, security)),
    )
    .await;

    assert!(
        !matches!(connected, Ok(Ok(_))),
        "an untrusted broker is refused"
    );
    let group = tokio::task::spawn_blocking(move || server.join().expect("server"))
        .await
        .expect("join");
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(group, Some(NamedGroup::X25519MLKEM768));
}
