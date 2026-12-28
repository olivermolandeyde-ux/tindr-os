// SPDX-License-Identifier: Apache-2.0
//! The client against a rustls server with a real chain of certificates: a root, an
//! intermediate and the server's own, with RSA keys and with elliptic curves.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

#[allow(deprecated)]
use rustls::crypto::ring::{cipher_suite, default_provider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use zelqa_net::tls::{Anchor, Client, TlsError, anchor_of};

macro_rules! der {
    ($name:literal) => {
        include_bytes!(concat!("data/", $name, ".der")).as_slice()
    };
}

/// A time at which the test certificates hold, in seconds since 1970.
const NOW: u64 = 1_900_000_000;

struct Server {
    chain: Vec<&'static [u8]>,
    key: &'static [u8],
    suite: rustls::SupportedCipherSuite,
}

fn rsa() -> Server {
    Server {
        chain: vec![der!("rsa-leaf"), der!("rsa-int")],
        key: der!("rsa-leaf.key"),
        suite: cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
    }
}

fn ec() -> Server {
    Server {
        chain: vec![der!("ec-leaf"), der!("ec-int")],
        key: der!("ec-leaf.key"),
        suite: cipher_suite::TLS13_AES_128_GCM_SHA256,
    }
}

fn anchors(root: &'static [u8]) -> &'static [Anchor<'static>] {
    Box::leak(Box::new([anchor_of(root).expect("a root")]))
}

/// Connects, says `ping` and gives what came back.
#[allow(deprecated)]
fn talk(server: Server, host: &str, root: &'static [u8], now: u64) -> Result<Vec<u8>, TlsError> {
    let provider = rustls::crypto::CryptoProvider {
        cipher_suites: vec![server.suite],
        ..default_provider()
    };
    let chain = server
        .chain
        .iter()
        .map(|&c| CertificateDer::from(c.to_vec()));
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(server.key.to_vec()));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[server.suite.version()])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain.collect(), key)
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let serving = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut conn = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut tls = rustls::Stream::new(&mut conn, &mut stream);
        let mut asked = [0u8; 4];
        if tls.read_exact(&mut asked).is_ok() {
            let _ = tls.write_all(b"pong");
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    });
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let answer = run(&mut stream, host, anchors(root), now);
    drop(stream);
    serving.join().unwrap();
    answer
}

fn run(
    stream: &mut TcpStream,
    host: &str,
    anchors: &'static [Anchor<'static>],
    now: u64,
) -> Result<Vec<u8>, TlsError> {
    let mut client = Client::with_anchors(host, anchors, now, b"entropy for a test")?;
    stream.write_all(&client.take_out()).unwrap();
    let mut got = Vec::new();
    let mut asked = false;
    let mut buf = [0u8; 4096];
    while !client.is_closed() {
        let n = stream.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        client.feed(&buf[..n])?;
        let out = client.take_out();
        if !out.is_empty() {
            stream.write_all(&out).unwrap();
        }
        if client.is_handshake_done() && !asked {
            asked = true;
            stream.write_all(&client.write_app(b"ping")?).unwrap();
        }
        got.extend_from_slice(&client.take_app());
    }
    Ok(got)
}

#[test]
fn a_chain_to_a_known_root_is_believed() {
    let answer = talk(rsa(), "kjede.test", der!("rsa-root"), NOW);
    assert_eq!(answer.as_deref(), Ok(b"pong".as_slice()));
    // Elliptic curves, a name that matches a wildcard, and the other cipher.
    let answer = talk(ec(), "www.kjede.test", der!("ec-root"), NOW);
    assert_eq!(answer.as_deref(), Ok(b"pong".as_slice()));
}

#[test]
fn a_server_with_nothing_newer_than_1_2_is_talked_to() {
    let rsa_suites = [
        cipher_suite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
        cipher_suite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
    ];
    for suite in rsa_suites {
        let server = Server { suite, ..rsa() };
        let answer = talk(server, "kjede.test", der!("rsa-root"), NOW);
        assert_eq!(answer.as_deref(), Ok(b"pong".as_slice()), "{suite:?}");
        // It is believed no more easily.
        let server = Server { suite, ..rsa() };
        let answer = talk(server, "annet.test", der!("rsa-root"), NOW);
        assert_eq!(answer.unwrap_err(), TlsError::HostnameMismatch);
        let server = Server { suite, ..rsa() };
        let answer = talk(server, "kjede.test", der!("ec-root"), NOW);
        assert_eq!(answer.unwrap_err(), TlsError::UnknownIssuer);
    }
    for suite in [
        cipher_suite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
        cipher_suite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
    ] {
        let server = Server { suite, ..ec() };
        let answer = talk(server, "www.kjede.test", der!("ec-root"), NOW);
        assert_eq!(answer.as_deref(), Ok(b"pong".as_slice()), "{suite:?}");
    }
}

#[test]
fn what_is_not_proven_is_refused() {
    let refused = |server, host, root, now| talk(server, host, root, now).unwrap_err();
    // Another root.
    assert_eq!(
        refused(rsa(), "kjede.test", der!("ec-root"), NOW),
        TlsError::UnknownIssuer
    );
    // The intermediate is not sent.
    let mut alone = rsa();
    alone.chain.truncate(1);
    assert_eq!(
        refused(alone, "kjede.test", der!("rsa-root"), NOW),
        TlsError::UnknownIssuer
    );
    // What signed the server's certificate may not sign certificates.
    let mut forged = rsa();
    forged.chain = vec![der!("notca-leaf"), der!("notca-int")];
    assert_eq!(
        refused(forged, "kjede.test", der!("rsa-root"), NOW),
        TlsError::UnknownIssuer
    );
    // Another name.
    assert_eq!(
        refused(rsa(), "annet.test", der!("rsa-root"), NOW),
        TlsError::HostnameMismatch
    );
    // Before and after the time it holds.
    for now in [1_000_000_000, 6_000_000_000] {
        assert_eq!(
            refused(rsa(), "kjede.test", der!("rsa-root"), now),
            TlsError::Expired
        );
    }
}
