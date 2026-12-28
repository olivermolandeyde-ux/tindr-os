// SPDX-License-Identifier: Apache-2.0
//! Host tests for the TLS 1.3 client: ClientHello layout, X.509 parsing,
//! hostname rules and malformed input handling.

use alloc::vec::Vec;

use crate::tests::Rng;
use crate::tls::{self, Client, TlsError};

const CERT: &[u8] = include_bytes!("../../../xtask/testdata/tls-cert.der");

fn new_client(host: &str, entropy: &[u8]) -> Result<Client, TlsError> {
    Client::new(host, CERT, entropy)
}

fn ext(exts: &[u8], want: u16) -> Option<&[u8]> {
    let mut pos = 0usize;
    while pos + 4 <= exts.len() {
        let typ = u16::from_be_bytes([exts[pos], exts[pos + 1]]);
        let len = u16::from_be_bytes([exts[pos + 2], exts[pos + 3]]) as usize;
        let start = pos + 4;
        let end = start.checked_add(len)?;
        if end > exts.len() {
            return None;
        }
        if typ == want {
            return Some(&exts[start..end]);
        }
        pos = end;
    }
    None
}

#[test]
fn tls_client_hello_layout() {
    let mut c = new_client("zelqa.test", b"test entropy one").unwrap();
    let out = c.take_out();
    // Record(5) + handshake header(4) + body.
    assert_eq!(out[0], 0x16);
    assert_eq!(&out[1..3], &[0x03, 0x03]);
    let rec_len = u16::from_be_bytes([out[3], out[4]]) as usize;
    assert_eq!(out.len(), 5 + rec_len);
    assert_eq!(out[5], 0x01);
    let hs_len = ((out[6] as usize) << 16) | ((out[7] as usize) << 8) | out[8] as usize;
    assert_eq!(hs_len, rec_len - 4);
    let body = &out[9..5 + rec_len];
    assert_eq!(&body[0..2], &[0x03, 0x03]);
    let random = &body[2..34];
    assert_eq!(random, &c.client_random());
    assert_ne!(random, &[0u8; 32]);
    let sid_len = body[34] as usize;
    assert_eq!(sid_len, 32);
    let mut pos = 35 + sid_len;
    let suites_len = u16::from_be_bytes([body[pos], body[pos + 1]]) as usize;
    pos += 2;
    assert_eq!(suites_len, 12);
    assert_eq!(
        u16::from_be_bytes([body[pos], body[pos + 1]]),
        tls::CIPHER_CHACHA20_POLY1305_SHA256
    );
    assert_eq!(
        u16::from_be_bytes([body[pos + 2], body[pos + 3]]),
        tls::CIPHER_AES_128_GCM_SHA256
    );
    // Then those of 1.2, all with keys agreed anew and records sealed as one.
    let older: Vec<u16> = (4..suites_len)
        .step_by(2)
        .map(|n| u16::from_be_bytes([body[pos + n], body[pos + n + 1]]))
        .collect();
    assert_eq!(older, [0xcca9, 0xcca8, 0xc02b, 0xc02f]);
    pos += suites_len;
    assert_eq!(body[pos], 1);
    assert_eq!(body[pos + 1], 0);
    pos += 2;
    let ext_len = u16::from_be_bytes([body[pos], body[pos + 1]]) as usize;
    pos += 2;
    assert_eq!(pos + ext_len, body.len());
    let exts = &body[pos..];
    // SNI carries the server name.
    let sni = ext(exts, 0x0000).unwrap();
    assert_eq!(sni, b"\x00\x0d\x00\x00\x0azelqa.test");
    // TLS 1.3 first, and 1.2, with the whole handshake bound to its secret.
    assert_eq!(ext(exts, 0x002b).unwrap(), &[0x04, 0x03, 0x04, 0x03, 0x03]);
    assert_eq!(ext(exts, 0x0017).unwrap(), &[] as &[u8]);
    // x25519 and secp256r1, with a key share in each.
    assert_eq!(
        ext(exts, 0x000a).unwrap(),
        &[0x00, 0x04, 0x00, 0x1d, 0x00, 0x17]
    );
    let share = ext(exts, 0x0033).unwrap();
    assert_eq!(&share[0..4], &[0x00, 0x69, 0x00, 0x1d]);
    assert_eq!(&share[4..6], &[0x00, 0x20]);
    let pubkey = &share[6..38];
    assert_eq!(&share[38..43], &[0x00, 0x17, 0x00, 0x41, 0x04]);
    assert_eq!(share.len(), 2 + 0x69);
    assert_ne!(pubkey, &[0u8; 32]);
    // signature_algorithms offers Ed25519, ECDSA and RSA.
    let sigs = ext(exts, 0x000d).unwrap();
    assert_eq!(usize::from(sigs[1]), sigs.len() - 2);
    for scheme in [
        [0x08, 0x07],
        [0x04, 0x03],
        [0x05, 0x03],
        [0x08, 0x04],
        [0x04, 0x01],
    ] {
        assert!(sigs[2..].chunks(2).any(|s| s == scheme), "{scheme:?}");
    }
    // The ClientHello goes alone: the dummy ChangeCipherSpec belongs to the next flight.
    assert_eq!(out.len(), 5 + rec_len);

    // The same entropy gives the same hello; different entropy does not.
    let mut c2 = new_client("zelqa.test", b"test entropy one").unwrap();
    assert_eq!(c2.take_out(), out);
    let mut c3 = new_client("zelqa.test", b"test entropy two").unwrap();
    assert_ne!(c3.take_out(), out);

    // Invalid inputs fail before any bytes are queued.
    assert!(new_client("", b"x").is_err());
    assert!(new_client("bad host", b"x").is_err());
    assert!(Client::new("zelqa.test", CERT, b"").is_err());
    assert!(Client::new("zelqa.test", b"not a cert", b"entropy").is_err());
}

#[test]
fn tls_certificate_parsing_and_hostname() {
    let parsed = tls::parsed(CERT).unwrap();
    assert!(parsed.dns_names.iter().any(|n| n == "zelqa.test"));
    assert!(parsed.dns_names.iter().any(|n| n == "localhost"));
    assert!(tls::verify_certificate(CERT, CERT, "zelqa.test").is_ok());
    assert!(tls::verify_certificate(CERT, CERT, "localhost").is_ok());
    assert_eq!(
        tls::verify_certificate(CERT, CERT, "other.test").unwrap_err(),
        TlsError::HostnameMismatch
    );

    // Tampering with the signed TBS bytes or the signature is rejected.
    let mut bad = CERT.to_vec();
    let tbs_len = 214usize.min(bad.len() - 1);
    bad[tbs_len] ^= 0x01;
    assert!(tls::verify_certificate(&bad, CERT, "zelqa.test").is_err());
    let mut bad_sig = CERT.to_vec();
    let last = bad_sig.len() - 1;
    bad_sig[last] ^= 0x80;
    assert!(tls::verify_certificate(&bad_sig, CERT, "zelqa.test").is_err());
    // Truncated DER never panics.
    for n in 0..CERT.len() {
        assert!(tls::parsed(&CERT[..n]).is_err());
    }

    // Hostname rules, including the single-label wildcard.
    assert!(tls::hostname_matches("zelqa.test", "ZELQA.TEST"));
    assert!(tls::hostname_matches("*.zelqa.test", "a.zelqa.test"));
    assert!(!tls::hostname_matches("*.zelqa.test", "a.b.zelqa.test"));
    assert!(!tls::hostname_matches("*.zelqa.test", "zelqa.test"));
    assert!(!tls::hostname_matches("zelqa.test", "zelqa.test.evil"));
    assert!(!tls::hostname_matches("zelqa.test", "zelqa.test."));
    assert!(!tls::hostname_matches("a*.test", "abc.test"));
}

#[test]
fn tls_malformed_records_are_rejected() {
    // Wrong record version.
    let mut c = new_client("zelqa.test", b"e1").unwrap();
    let _ = c.take_out();
    assert_eq!(
        c.feed(&[0x16, 0x03, 0x00, 0x00, 0x01, 0x00]).unwrap_err(),
        TlsError::BadRecord
    );
    // Some servers say 1.0 on their first record, as RFC 5246 lets them; nothing more
    // follows from it, and never after that.
    let mut c = new_client("zelqa.test", b"e1").unwrap();
    assert_eq!(c.feed(&[0x16, 0x03, 0x01, 0x00, 0x01, 0x00]), Ok(()));
    // Truncated record waits for more bytes without an error.
    let mut c = new_client("zelqa.test", b"e2").unwrap();
    let _ = c.take_out();
    assert_eq!(c.feed(&[0x16, 0x03, 0x03, 0x00, 0x10, 0x02]), Ok(()));
    // Oversized record length.
    let mut c = new_client("zelqa.test", b"e3").unwrap();
    let _ = c.take_out();
    assert_eq!(
        c.feed(&[0x17, 0x03, 0x03, 0xff, 0xff]).unwrap_err(),
        TlsError::TooLarge
    );
    // Bad ChangeCipherSpec payload.
    let mut c = new_client("zelqa.test", b"e4").unwrap();
    let _ = c.take_out();
    assert_eq!(
        c.feed(&[0x14, 0x03, 0x00, 0x01, 0x02]).unwrap_err(),
        TlsError::BadRecord
    );
    // Plaintext alert fails the handshake.
    let mut c = new_client("zelqa.test", b"e5").unwrap();
    let _ = c.take_out();
    assert_eq!(
        c.feed(&[0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28])
            .unwrap_err(),
        TlsError::PeerAlert(40)
    );
    // Plaintext handshake that is not a ServerHello.
    let mut c = new_client("zelqa.test", b"e6").unwrap();
    let _ = c.take_out();
    assert_eq!(
        c.feed(&[0x16, 0x03, 0x03, 0x00, 0x04, 0x0e, 0x00, 0x00, 0x00])
            .unwrap_err(),
        TlsError::BadHandshake
    );
    // An encrypted record before ServerHello is refused.
    let mut c = new_client("zelqa.test", b"e7").unwrap();
    let _ = c.take_out();
    let mut early = Vec::from(&[0x17, 0x03, 0x03, 0x00, 0x11][..]);
    early.extend_from_slice(&[0u8; 17]);
    assert_eq!(c.feed(&early).unwrap_err(), TlsError::BadRecord);
    // Application data and Finished are refused before the handshake completes.
    let mut c = new_client("zelqa.test", b"e8").unwrap();
    let _ = c.take_out();
    assert_eq!(c.write_app(b"hi").unwrap_err(), TlsError::Incomplete);
    assert_eq!(c.close().unwrap_err(), TlsError::Closed);
}

#[test]
fn tls_fuzz_feed_never_panics() {
    let mut rng = Rng::new(0x544c_5331_3346_555a);
    for _ in 0..1500 {
        let n = rng.below(200);
        let bytes = rng.bytes(n);
        let mut c = new_client("zelqa.test", &rng.bytes(8)).unwrap();
        let _ = c.take_out();
        let _ = c.feed(&bytes);
        let _ = c.take_out();
        let _ = c.take_app();
        let _ = c.write_app(b"data");
    }
    // Random bytes that start with a valid record header.
    for _ in 0..1500 {
        let mut data = Vec::new();
        data.extend_from_slice(&[0x16, 0x03, 0x03]);
        let n = rng.below(64);
        data.extend_from_slice(&(n as u16).to_be_bytes());
        let body = rng.bytes(n);
        data.extend_from_slice(&body);
        let mut c = new_client("zelqa.test", b"fuzz seed").unwrap();
        let _ = c.take_out();
        let _ = c.feed(&data);
    }
}
