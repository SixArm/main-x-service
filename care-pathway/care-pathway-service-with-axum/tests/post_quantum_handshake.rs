//! What the S3 artifact store actually negotiates
//! (`spec/post-quantum-cryptography`): a local TLS server records the key
//! exchange group of the real client's handshake. The AWS SDK builds its own
//! TLS configuration, so the process default says nothing about it.

#![cfg(feature = "s3")]

use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use care_pathway_service::bulk::store::from_backend;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{NamedGroup, ServerConfig, ServerConnection};

/// Set in the child process, whose environment points the store at the server.
const CHILD: &str = "PQC_S3_CHILD";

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

/// The child half: one write through the store, as the environment says. The
/// store reads its endpoint from the environment, which a test may not change
/// in its own process.
#[tokio::test]
async fn s3_client_child() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let store = from_backend("s3").await.expect("an s3 store");
    assert!(
        store.put("probe", b"x").await.is_err(),
        "the certificate is not trusted"
    );
}

#[test]
fn the_s3_store_negotiates_the_post_quantum_hybrid() {
    let (port, server) = recording_server();

    let status = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", "s3_client_child"])
        .env(CHILD, "1")
        .env("CARE_PATHWAY_BULK_S3_BUCKET", "probe")
        .env(
            "CARE_PATHWAY_BULK_S3_ENDPOINT",
            format!("https://localhost:{port}"),
        )
        .env("AWS_ACCESS_KEY_ID", "probe")
        .env("AWS_SECRET_ACCESS_KEY", "probe")
        .env("AWS_MAX_ATTEMPTS", "1")
        .env("AWS_EC2_METADATA_DISABLED", "true")
        .status()
        .expect("run the child");

    assert!(status.success(), "the child failed");
    let group = server.join().expect("server");
    assert_eq!(group, Some(NamedGroup::X25519MLKEM768));
}
