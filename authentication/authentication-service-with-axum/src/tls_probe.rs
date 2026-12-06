//! Test support: a local TLS server that records the key exchange group a
//! client negotiates (`spec/post-quantum-cryptography`).

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{NamedGroup, ServerConfig, ServerConnection};

/// A running server: where to connect, and the group of its one connection.
pub struct Probe {
    /// The port on `localhost`.
    pub port: u16,
    handle: JoinHandle<Option<NamedGroup>>,
}

impl Probe {
    /// The group the client negotiated, or `None` if it got no that far.
    pub fn group(self) -> Option<NamedGroup> {
        self.handle.join().expect("server")
    }
}

/// A server that speaks TLS from the first byte.
pub fn https() -> Probe {
    start(|_| {})
}

/// A server that speaks SMTP up to `STARTTLS`.
pub fn smtp_starttls() -> Probe {
    start(|stream| {
        reply(stream, "220 localhost ESMTP\r\n");
        command(stream, "EHLO");
        reply(stream, "250-localhost\r\n250 STARTTLS\r\n");
        command(stream, "STARTTLS");
        reply(stream, "220 go ahead\r\n");
    })
}

/// Accepts the hybrid and the classical groups, so the client's offer decides.
fn start(preamble: fn(&mut TcpStream)) -> Probe {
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
    let handle = std::thread::spawn(move || {
        let mut stream = accept(&listener);
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        preamble(&mut stream);
        negotiated(stream, Arc::new(config))
    });
    Probe { port, handle }
}

fn reply(stream: &mut TcpStream, text: &str) {
    stream.write_all(text.as_bytes()).expect("reply");
}

/// Read one line, which must start with `verb`.
fn command(stream: &mut TcpStream, verb: &str) {
    let mut line = Vec::new();
    let mut byte = [0];
    while !line.ends_with(b"\n") {
        stream.read_exact(&mut byte).expect("a command");
        line.push(byte[0]);
    }
    let line = String::from_utf8_lossy(&line);
    assert!(line.starts_with(verb), "expected {verb}, got {line}");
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
    let mut connection = ServerConnection::new(config).expect("connection");
    while connection.is_handshaking() {
        if connection.complete_io(&mut stream).is_err() {
            break;
        }
    }
    connection
        .negotiated_key_exchange_group()
        .map(rustls::crypto::SupportedKxGroup::name)
}
