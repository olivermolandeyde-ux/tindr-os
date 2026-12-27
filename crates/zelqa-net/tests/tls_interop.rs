// SPDX-License-Identifier: Apache-2.0
//! Host interop test: the `no_std` TLS 1.3 client talks to a rustls server
//! over loopback, checks the certificate and host name, and exchanges HTTP-like
//! application data in both directions.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use zelqa_net::tls::{Client, TlsError};

const CERT_DER: &[u8] = include_bytes!("../../../xtask/testdata/tls-cert.der");
const KEY_DER: &[u8] = include_bytes!("../../../xtask/testdata/tls-key.der");

#[allow(deprecated)]
fn server_config(only: &'static dyn rustls::crypto::SupportedKxGroup) -> Arc<rustls::ServerConfig> {
    let cert = CertificateDer::from(CERT_DER.to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY_DER.to_vec()));
    let mut provider = rustls::crypto::ring::default_provider();
    provider.kx_groups = vec![only];
    let provider = Arc::new(provider);
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    Arc::new(config)
}

/// Serves one HTTP-over-TLS connection: reads the request, writes a fixed
/// status line, headers and body, then closes.
fn serve_one(mut stream: TcpStream, config: Arc<rustls::ServerConfig>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut conn = rustls::ServerConnection::new(config).unwrap();
    let mut tls = rustls::Stream::new(&mut conn, &mut stream);
    let mut req = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = match tls.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        req.extend_from_slice(&buf[..n]);
        if req.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    // A client that rejects the certificate closes the connection without a request.
    if !req.starts_with(b"GET /hello HTTP/1.1\r\n") {
        return;
    }
    let body = b"hello over tls\n";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    tls.write_all(response.as_bytes()).unwrap();
    tls.write_all(body).unwrap();
    tls.flush().unwrap();
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

fn run_client(stream: &mut TcpStream, host: &str, entropy: &[u8]) -> Result<Vec<u8>, TlsError> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut client = Client::new(host, CERT_DER, entropy)?;
    let hello = client.take_out();
    stream.write_all(&hello).unwrap();
    let mut received = Vec::new();
    let mut request_sent = false;
    let mut second = false;
    let mut buf = [0u8; 4096];
    loop {
        let n = match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                break;
            }
            Err(e) => panic!("read: {e}"),
        };
        client.feed(&buf[..n])?;
        let out = client.take_out();
        if !out.is_empty() {
            // The second flight begins with the dummy ChangeCipherSpec.
            if !second {
                assert_eq!(out[..6], [0x14, 0x03, 0x03, 0x00, 0x01, 0x01]);
                second = true;
            }
            stream.write_all(&out).unwrap();
        }
        received.extend_from_slice(&client.take_app());
        if client.is_handshake_done() && !request_sent {
            request_sent = true;
            let req = b"GET /hello HTTP/1.1\r\nHost: zelqa.test\r\nConnection: close\r\n\r\n";
            let records = client.write_app(req)?;
            stream.write_all(&records).unwrap();
        }
        if request_sent && received.ends_with(b"hello over tls\n") {
            break;
        }
        if client.is_closed() {
            break;
        }
    }
    Ok(received)
}

#[test]
fn tls_client_interoperates_with_rustls_server() {
    interoperates(rustls::crypto::ring::kx_group::X25519);
}

/// As some large sites are: P-256 and nothing else.
#[test]
fn tls_client_interoperates_with_a_server_that_has_only_p256() {
    interoperates(rustls::crypto::ring::kx_group::SECP256R1);
}

fn interoperates(group: &'static dyn rustls::crypto::SupportedKxGroup) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let config = server_config(group);
    let server_config = config.clone();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            match listener.accept() {
                Ok((stream, _)) => serve_one(stream, server_config.clone()),
                Err(e) => panic!("accept: {e}"),
            }
        }
    });

    // Good server name: handshake completes and HTTP moves over TLS.
    let mut stream = TcpStream::connect(addr).unwrap();
    let received = run_client(&mut stream, "zelqa.test", b"interop entropy one").unwrap();
    let text = String::from_utf8(received).unwrap();
    assert!(
        text.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {text:?}"
    );
    assert!(
        text.ends_with("\r\n\r\nhello over tls\n"),
        "response: {text:?}"
    );

    // Wrong server name: the certificate check fails and no data is trusted.
    let mut stream = TcpStream::connect(addr).unwrap();
    let err = run_client(&mut stream, "other.test", b"interop entropy two").unwrap_err();
    assert_eq!(err, TlsError::HostnameMismatch);

    server.join().unwrap();
}
