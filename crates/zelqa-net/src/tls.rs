// SPDX-License-Identifier: Apache-2.0
//! TLS client protocol logic: 1.3 (RFC 8446), and 1.2 for servers with nothing newer
//! (in `older`).
//!
//! Sans-I/O client: the caller feeds received TCP bytes and sends the bytes the
//! client queues. The handshake uses X25519 key exchange, HKDF-SHA256, the
//! ChaCha20-Poly1305 AEAD and Ed25519 or P-256 ECDSA certificate signatures.
//! Every cryptographic primitive comes from the reviewed crates listed in
//! `docs/third-party.md`; this module implements the protocol framing, key
//! schedule labels, X.509 parsing and hostname verification around them.
//!
//! Bounds: record sizes, handshake message sizes, the certificate list and the
//! decrypted application buffer all have fixed caps. Malformed input returns a
//! [`TlsError`] instead of panicking.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use aes_gcm::Aes128Gcm;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

mod older;

pub use crate::x509::{Anchor, anchor_of};
use crate::x509::{PublicKey, SigAlg, parse_certificate, verify_chain, verify_signature};
#[cfg(test)]
pub(crate) use crate::x509::{hostname_matches, parse_certificate as parsed};

/// Checks one certificate against the one that signed it, for the tests.
#[cfg(test)]
pub(crate) fn verify_certificate(cert: &[u8], root: &[u8], host: &str) -> Result<(), TlsError> {
    let root = parse_certificate(root)?;
    let anchor = Anchor {
        subject: root.subject,
        spki: root.spki_raw,
    };
    verify_chain(&[cert], core::iter::once(anchor), host, None).map(drop)
}

/// TLS 1.3 cipher suite `TLS_CHACHA20_POLY1305_SHA256`.
pub const CIPHER_CHACHA20_POLY1305_SHA256: u16 = 0x1303;
/// TLS 1.3 cipher suite `TLS_AES_128_GCM_SHA256`, which every server has.
pub const CIPHER_AES_128_GCM_SHA256: u16 = 0x1301;
/// Supported group `x25519`.
pub const GROUP_X25519: u16 = 0x001d;
/// Supported group `secp256r1` (P-256), which some large sites will have and no other.
pub const GROUP_SECP256R1: u16 = 0x0017;
/// Signature scheme `ed25519`.
pub const SIG_ED25519: u16 = 0x0807;
/// Signature scheme `ecdsa_secp256r1_sha256`.
pub const SIG_ECDSA_SECP256R1_SHA256: u16 = 0x0403;
/// The other signature schemes understood: in the handshake and, with PKCS #1, in
/// certificates only.
pub const SIG_ECDSA_SECP384R1_SHA384: u16 = 0x0503;
pub const SIG_RSA_PSS_SHA256: u16 = 0x0804;
pub const SIG_RSA_PSS_SHA384: u16 = 0x0805;
pub const SIG_RSA_PSS_SHA512: u16 = 0x0806;
const SIG_RSA_PKCS1: [u16; 3] = [0x0401, 0x0501, 0x0601];

/// Largest handshake record payload we send (RFC 8446 allows 2^14).
pub const MAX_RECORD_PLAINTEXT: usize = 16_384;
/// Largest record payload we accept (ciphertext plus AEAD tag plus slack).
pub const MAX_RECORD_CIPHERTEXT: usize = 16_384 + 256;
/// Largest decrypted application buffer kept in memory.
pub const MAX_APP_BYTES: usize = 1024 * 1024;
/// Largest raw input buffer (partial records from the socket).
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
/// Largest single handshake message body.
pub const MAX_HANDSHAKE_BYTES: usize = 32 * 1024;
/// Largest certificate list accepted in a Certificate message.
pub const MAX_CERT_LIST_BYTES: usize = 32 * 1024;
/// The most certificates a server may send.
const MAX_CHAIN: usize = 10;

/// Errors from the TLS client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsError {
    /// The TLS record header or framing is invalid.
    BadRecord,
    /// A handshake message has an unexpected type or malformed body.
    BadHandshake,
    /// The server selected a cipher suite or version we did not offer.
    Unsupported,
    /// The X.509 certificate or its chain is invalid.
    BadCertificate,
    /// The certificate is not valid yet, or no longer.
    Expired,
    /// No chain leads from the certificate to a root that is trusted.
    UnknownIssuer,
    /// The certificate does not cover the requested server name.
    HostnameMismatch,
    /// A CertificateVerify or Finished signature did not verify.
    BadSignature,
    /// The X25519 key exchange produced an invalid shared secret.
    BadKeyExchange,
    /// AEAD authentication failed on a record.
    Decrypt,
    /// The server sent a fatal alert or closed during the handshake; the alert's
    /// number as RFC 8446 has it.
    PeerAlert(u8),
    /// The peer closed the TLS session cleanly.
    Closed,
    /// A length exceeds a fixed cap.
    TooLarge,
    /// The handshake is not complete yet.
    Incomplete,
    /// An internal crypto operation failed.
    Crypto,
}

impl TlsError {
    /// A short English description, also used by `Display`.
    pub fn message(self) -> &'static str {
        match self {
            TlsError::BadRecord => "invalid TLS record",
            TlsError::BadHandshake => "invalid TLS handshake message",
            TlsError::Unsupported => "unsupported TLS cipher, group or version",
            TlsError::BadCertificate => "invalid TLS certificate",
            TlsError::Expired => "certificate is outside its time of validity",
            TlsError::UnknownIssuer => "certificate is not signed by a trusted authority",
            TlsError::HostnameMismatch => "certificate does not match the server name",
            TlsError::BadSignature => "TLS signature did not verify",
            TlsError::BadKeyExchange => "invalid key exchange shared secret",
            TlsError::Decrypt => "TLS record authentication failed",
            TlsError::PeerAlert(_) => "TLS peer sent an alert",
            TlsError::Closed => "TLS session is closed",
            TlsError::TooLarge => "TLS data exceeds a size limit",
            TlsError::Incomplete => "TLS handshake is not complete",
            TlsError::Crypto => "crypto operation failed",
        }
    }
}

impl core::fmt::Display for TlsError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.message())
    }
}

// ---------------------------------------------------------------------------
// Byte readers

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn u8(&mut self) -> Result<u8, TlsError> {
        let b = *self.data.get(self.pos).ok_or(TlsError::BadHandshake)?;
        self.pos += 1;
        Ok(b)
    }

    fn u16(&mut self) -> Result<u16, TlsError> {
        let hi = self.u8()?;
        let lo = self.u8()?;
        Ok(u16::from_be_bytes([hi, lo]))
    }

    fn u24(&mut self) -> Result<usize, TlsError> {
        let a = self.u8()?;
        let b = self.u8()?;
        let c = self.u8()?;
        Ok(((a as usize) << 16) | ((b as usize) << 8) | c as usize)
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], TlsError> {
        let end = self.pos.checked_add(n).ok_or(TlsError::BadHandshake)?;
        if end > self.data.len() {
            return Err(TlsError::BadHandshake);
        }
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn vec8(&mut self) -> Result<&'a [u8], TlsError> {
        let n = self.u8()? as usize;
        self.bytes(n)
    }

    fn vec16(&mut self) -> Result<&'a [u8], TlsError> {
        let n = self.u16()? as usize;
        self.bytes(n)
    }

    fn vec24(&mut self) -> Result<&'a [u8], TlsError> {
        let n = self.u24()?;
        self.bytes(n)
    }

    fn done(&self) -> bool {
        self.pos == self.data.len()
    }
}

fn transcript_hash(h: &Sha256) -> [u8; 32] {
    h.clone().finalize().into()
}

// ---------------------------------------------------------------------------
// Key schedule (RFC 8446 section 7.1)

fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
    let (prk, _) = Hkdf::<Sha256>::extract(Some(salt), ikm);
    let mut out = [0u8; 32];
    out.copy_from_slice(&prk);
    out
}

fn expand_label(
    secret: &[u8; 32],
    label: &[u8],
    context: &[u8],
    out: &mut [u8],
) -> Result<(), TlsError> {
    let full_len = 6 + label.len();
    if full_len > 255 || context.len() > 255 || out.len() > u16::MAX as usize {
        return Err(TlsError::Crypto);
    }
    let mut info = [0u8; 128];
    let mut pos = 0usize;
    let length = out.len() as u16;
    info[0..2].copy_from_slice(&length.to_be_bytes());
    pos += 2;
    info[pos] = full_len as u8;
    pos += 1;
    info[pos..pos + 6].copy_from_slice(b"tls13 ");
    pos += 6;
    info[pos..pos + label.len()].copy_from_slice(label);
    pos += label.len();
    info[pos] = context.len() as u8;
    pos += 1;
    if pos + context.len() > info.len() {
        return Err(TlsError::Crypto);
    }
    info[pos..pos + context.len()].copy_from_slice(context);
    pos += context.len();
    let hkdf = Hkdf::<Sha256>::from_prk(secret).map_err(|_| TlsError::Crypto)?;
    hkdf.expand(&info[..pos], out).map_err(|_| TlsError::Crypto)
}

fn derive_secret(secret: &[u8; 32], label: &[u8], hash: &[u8; 32]) -> Result<[u8; 32], TlsError> {
    let mut out = [0u8; 32];
    expand_label(secret, label, hash, &mut out)?;
    Ok(out)
}

fn hmac_sha256(key: &[u8; 32], data: &[u8]) -> Result<[u8; 32], TlsError> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).map_err(|_| TlsError::Crypto)?;
    mac.update(data);
    let bytes = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// ---------------------------------------------------------------------------
// Record protection

#[derive(Clone, Copy, PartialEq, Eq)]
enum Suite {
    ChaCha20,
    Aes128,
}

#[derive(Clone)]
struct KeySet {
    suite: Suite,
    key: [u8; 32],
    iv: [u8; 12],
    seq: u64,
}

impl core::fmt::Debug for KeySet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "KeySet(seq={})", self.seq)
    }
}

impl KeySet {
    fn from_secret(suite: Suite, secret: &[u8; 32]) -> Result<Self, TlsError> {
        // AES-128 takes the first half; the length is part of what is derived.
        let mut key = [0u8; 32];
        let wide = if suite == Suite::Aes128 { 16 } else { 32 };
        expand_label(secret, b"key", b"", &mut key[..wide])?;
        let mut iv = [0u8; 12];
        expand_label(secret, b"iv", b"", &mut iv)?;
        Ok(KeySet {
            suite,
            key,
            iv,
            seq: 0,
        })
    }

    fn nonce(&self) -> Result<[u8; 12], TlsError> {
        if self.seq == u64::MAX {
            return Err(TlsError::BadRecord);
        }
        let mut nonce = self.iv;
        let seq = self.seq.to_be_bytes();
        for (n, s) in nonce[4..].iter_mut().zip(seq.iter()) {
            *n ^= *s;
        }
        Ok(nonce)
    }

    fn seal(&self, nonce: &[u8; 12], payload: Payload<'_, '_>) -> Result<Vec<u8>, TlsError> {
        let nonce = Nonce::from_slice(nonce);
        match self.suite {
            Suite::ChaCha20 => {
                ChaCha20Poly1305::new(Key::from_slice(&self.key)).encrypt(nonce, payload)
            }
            Suite::Aes128 => Aes128Gcm::new_from_slice(&self.key[..16])
                .map_err(|_| TlsError::Crypto)?
                .encrypt(nonce, payload),
        }
        .map_err(|_| TlsError::Crypto)
    }

    fn open(&self, nonce: &[u8; 12], payload: Payload<'_, '_>) -> Result<Vec<u8>, TlsError> {
        let nonce = Nonce::from_slice(nonce);
        match self.suite {
            Suite::ChaCha20 => {
                ChaCha20Poly1305::new(Key::from_slice(&self.key)).decrypt(nonce, payload)
            }
            Suite::Aes128 => Aes128Gcm::new_from_slice(&self.key[..16])
                .map_err(|_| TlsError::Crypto)?
                .decrypt(nonce, payload),
        }
        .map_err(|_| TlsError::Decrypt)
    }
}

fn encrypt_record(ks: &mut KeySet, inner_type: u8, content: &[u8]) -> Result<Vec<u8>, TlsError> {
    if content.len() > MAX_RECORD_PLAINTEXT {
        return Err(TlsError::TooLarge);
    }
    let nonce = ks.nonce()?;
    let mut inner = Vec::with_capacity(content.len() + 1);
    inner.extend_from_slice(content);
    inner.push(inner_type);
    let ciphertext_len = inner.len() + 16;
    if ciphertext_len > MAX_RECORD_CIPHERTEXT || ciphertext_len > u16::MAX as usize {
        return Err(TlsError::TooLarge);
    }
    let mut header = [0u8; 5];
    header[0] = 0x17;
    header[1] = 0x03;
    header[2] = 0x03;
    header[3..5].copy_from_slice(&(ciphertext_len as u16).to_be_bytes());
    let ct = ks.seal(
        &nonce,
        Payload {
            msg: &inner,
            aad: &header,
        },
    )?;
    ks.seq += 1;
    let mut out = Vec::with_capacity(5 + ct.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn decrypt_record(ks: &mut KeySet, payload: &[u8]) -> Result<(u8, Vec<u8>), TlsError> {
    if payload.len() < 17 || payload.len() > MAX_RECORD_CIPHERTEXT {
        return Err(TlsError::BadRecord);
    }
    let nonce = ks.nonce()?;
    let mut header = [0u8; 5];
    header[0] = 0x17;
    header[1] = 0x03;
    header[2] = 0x03;
    header[3..5].copy_from_slice(&(payload.len() as u16).to_be_bytes());
    let plain = ks.open(
        &nonce,
        Payload {
            msg: payload,
            aad: &header,
        },
    )?;
    ks.seq += 1;
    let mut end = plain.len();
    while end > 0 && plain[end - 1] == 0 {
        end -= 1;
    }
    if end == 0 {
        return Err(TlsError::BadRecord);
    }
    let inner_type = plain[end - 1];
    Ok((inner_type, plain[..end - 1].to_vec()))
}

/// The message that says the keys are changed (RFC 8446, 4.6.3).
const KEY_UPDATE: u8 = 0x18;

/// The secret after `secret` (RFC 8446, 7.2).
fn next_secret(secret: &[u8; 32]) -> Result<[u8; 32], TlsError> {
    let mut out = [0u8; 32];
    expand_label(secret, b"traffic upd", b"", &mut out)?;
    Ok(out)
}

fn handshake_message(typ: u8, body: &[u8]) -> Vec<u8> {
    let len = body.len();
    let mut out = Vec::with_capacity(4 + len);
    out.push(typ);
    out.push((len >> 16) as u8);
    out.push((len >> 8) as u8);
    out.push(len as u8);
    out.extend_from_slice(body);
    out
}

fn push_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn push_extension(v: &mut Vec<u8>, typ: u16, data: &[u8]) {
    push_u16(v, typ);
    push_u16(v, data.len() as u16);
    v.extend_from_slice(data);
}

fn valid_hostname(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
}

// ---------------------------------------------------------------------------
// Client

/// Whom the client believes about who a server is.
enum Trust {
    /// One root, given as a certificate; times are not looked at.
    Root { subject: Vec<u8>, spki: Vec<u8> },
    /// A store of roots, and the time now in seconds since 1970.
    Anchors(&'static [Anchor<'static>], u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HsExpect {
    EncryptedExtensions,
    Certificate,
    CertificateVerify,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    ServerHello,
    Encrypted(HsExpect),
    /// The server has 1.2.
    Older,
    Done,
}

/// A TLS 1.3 client connection. Create it with [`Client::new`], send what
/// [`Client::take_out`] returns, feed received bytes to [`Client::feed`] and
/// repeat until [`Client::is_handshake_done`] is true.
pub struct Client {
    server_name: String,
    trust: Trust,
    suite: Suite,
    transcript: Sha256,
    ephemeral: StaticSecret,
    /// The other key offered; the server chooses which of the two is used.
    ephemeral_p256: p256::SecretKey,
    client_random: [u8; 32],
    session_id: [u8; 32],
    stage: Stage,
    handshake_done: bool,
    closed: bool,
    hs_buf: Vec<u8>,
    inbuf: Vec<u8>,
    out: Vec<u8>,
    app_rx: Vec<u8>,
    handshake_secret: [u8; 32],
    client_hs_secret: [u8; 32],
    server_hs: Option<KeySet>,
    client_hs: Option<KeySet>,
    server_app: Option<KeySet>,
    client_app: Option<KeySet>,
    /// What the two above were made from, and the next ones will be.
    client_secret: [u8; 32],
    server_secret: [u8; 32],
    server_finished_key: [u8; 32],
    client_finished_key: [u8; 32],
    leaf_key: Option<PublicKey>,
    /// Of a server with 1.2, and the group its key was in.
    older: Option<older::Older>,
    group: u16,
}

impl core::fmt::Debug for Client {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Client")
            .field("server_name", &self.server_name)
            .field("stage", &self.stage)
            .field("handshake_done", &self.handshake_done)
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// Creates a client for `server_name`, trusting `root_cert_der` (DER). The
    /// caller supplies `entropy`; the client derives its random, session id and
    /// ephemeral X25519 key from it with HKDF-SHA256. The ClientHello is queued
    /// immediately; send it with [`Client::take_out`].
    pub fn new(server_name: &str, root_cert_der: &[u8], entropy: &[u8]) -> Result<Self, TlsError> {
        // Parse the root now so a bad trust anchor fails before any network I/O.
        let root = parse_certificate(root_cert_der)?;
        verify_signature(root.sig_alg, &root.spki, root.tbs_raw, root.signature)
            .map_err(|_| TlsError::BadCertificate)?;
        let trust = Trust::Root {
            subject: root.subject.to_vec(),
            spki: root.spki_raw.to_vec(),
        };
        Self::trusting(server_name, trust, entropy)
    }

    /// Creates a client that believes the roots of `anchors`, at `now` seconds since
    /// 1970: how a server on the web is checked.
    pub fn with_anchors(
        server_name: &str,
        anchors: &'static [Anchor<'static>],
        now: u64,
        entropy: &[u8],
    ) -> Result<Self, TlsError> {
        Self::trusting(server_name, Trust::Anchors(anchors, now), entropy)
    }

    fn trusting(server_name: &str, trust: Trust, entropy: &[u8]) -> Result<Self, TlsError> {
        if !valid_hostname(server_name) {
            return Err(TlsError::BadCertificate);
        }
        if entropy.is_empty() {
            return Err(TlsError::Crypto);
        }

        let hkdf = Hkdf::<Sha256>::new(None, entropy);
        let mut seed = [0u8; 128];
        hkdf.expand(b"zelqa-tls13-client-v1", &mut seed)
            .map_err(|_| TlsError::Crypto)?;
        let mut client_random = [0u8; 32];
        client_random.copy_from_slice(&seed[0..32]);
        let mut session_id = [0u8; 32];
        session_id.copy_from_slice(&seed[32..64]);
        let mut private = [0u8; 32];
        private.copy_from_slice(&seed[64..96]);
        let ephemeral = StaticSecret::from(private);
        // Fails only for a number outside the order of the curve, one in 2^32.
        let ephemeral_p256 =
            p256::SecretKey::from_slice(&seed[96..128]).map_err(|_| TlsError::Crypto)?;

        let mut client = Client {
            server_name: server_name.to_string(),
            trust,
            suite: Suite::ChaCha20,
            transcript: Sha256::new(),
            ephemeral,
            ephemeral_p256,
            client_random,
            session_id,
            stage: Stage::ServerHello,
            handshake_done: false,
            closed: false,
            hs_buf: Vec::new(),
            inbuf: Vec::new(),
            out: Vec::new(),
            app_rx: Vec::new(),
            handshake_secret: [0u8; 32],
            client_hs_secret: [0u8; 32],
            server_hs: None,
            client_hs: None,
            server_app: None,
            client_app: None,
            client_secret: [0u8; 32],
            server_secret: [0u8; 32],
            server_finished_key: [0u8; 32],
            client_finished_key: [0u8; 32],
            leaf_key: None,
            older: None,
            group: 0,
        };
        client.queue_client_hello()?;
        Ok(client)
    }

    /// The random bytes the client sent in its ClientHello.
    pub fn client_random(&self) -> [u8; 32] {
        self.client_random
    }

    /// True once the server Finished verified and the client Finished is queued.
    pub fn is_handshake_done(&self) -> bool {
        self.handshake_done
    }

    /// True after a close_notify alert from the server.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Takes the bytes queued for sending.
    pub fn take_out(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.out)
    }

    /// Takes the decrypted application data received so far.
    pub fn take_app(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.app_rx)
    }

    /// Appends received TCP bytes and processes every complete record. Returns
    /// an error on any protocol violation; send whatever [`Client::take_out`]
    /// then returns.
    pub fn feed(&mut self, data: &[u8]) -> Result<(), TlsError> {
        if self.inbuf.len() + data.len() > MAX_INPUT_BYTES {
            return Err(TlsError::TooLarge);
        }
        self.inbuf.extend_from_slice(data);
        self.process_records()
    }

    /// Encrypts application data into one or more TLS records. Requires the
    /// handshake to be complete.
    pub fn write_app(&mut self, data: &[u8]) -> Result<Vec<u8>, TlsError> {
        if !self.handshake_done {
            return Err(TlsError::Incomplete);
        }
        if self.closed {
            return Err(TlsError::Closed);
        }
        let mut out = Vec::new();
        for chunk in data.chunks(MAX_RECORD_PLAINTEXT) {
            let ks = self.client_app.as_mut().ok_or(TlsError::Incomplete)?;
            let record = match self.older {
                Some(_) => older::seal(ks, 0x17, chunk)?,
                None => encrypt_record(ks, 0x17, chunk)?,
            };
            out.extend_from_slice(&record);
        }
        Ok(out)
    }

    /// Queues an encrypted close_notify alert.
    pub fn close(&mut self) -> Result<(), TlsError> {
        if !self.handshake_done || self.closed {
            return Err(TlsError::Closed);
        }
        let ks = self.client_app.as_mut().ok_or(TlsError::Incomplete)?;
        let record = match self.older {
            Some(_) => older::seal(ks, 0x15, &[1, 0])?,
            None => encrypt_record(ks, 0x15, &[1, 0])?,
        };
        self.out.extend_from_slice(&record);
        self.closed = true;
        Ok(())
    }

    fn queue_client_hello(&mut self) -> Result<(), TlsError> {
        let ephemeral_public = X25519PublicKey::from(&self.ephemeral);
        let mut body = Vec::with_capacity(160);
        push_u16(&mut body, 0x0303);
        body.extend_from_slice(&self.client_random);
        body.push(self.session_id.len() as u8);
        body.extend_from_slice(&self.session_id);
        push_u16(&mut body, 2 * (2 + older::SUITES.len()) as u16);
        push_u16(&mut body, CIPHER_CHACHA20_POLY1305_SHA256);
        push_u16(&mut body, CIPHER_AES_128_GCM_SHA256);
        for suite in older::SUITES {
            push_u16(&mut body, suite);
        }
        body.push(1); // compression methods length
        body.push(0);

        let mut ext = Vec::with_capacity(120);
        // server_name (SNI)
        let host = self.server_name.as_bytes();
        let mut sni = Vec::with_capacity(host.len() + 5);
        push_u16(&mut sni, (host.len() + 3) as u16);
        sni.push(0);
        push_u16(&mut sni, host.len() as u16);
        sni.extend_from_slice(host);
        push_extension(&mut ext, 0x0000, &sni);
        // supported_versions: TLS 1.3, and 1.2 where there is no other
        push_extension(&mut ext, 0x002b, &[0x04, 0x03, 0x04, 0x03, 0x03]);
        older::push_extensions(&mut ext);
        // supported_groups: x25519, secp256r1
        push_extension(&mut ext, 0x000a, &[0x00, 0x04, 0x00, 0x1d, 0x00, 0x17]);
        // signature_algorithms
        let schemes = [
            SIG_ED25519,
            SIG_ECDSA_SECP256R1_SHA256,
            SIG_ECDSA_SECP384R1_SHA384,
            SIG_RSA_PSS_SHA256,
            SIG_RSA_PSS_SHA384,
            SIG_RSA_PSS_SHA512,
        ];
        let mut list = Vec::new();
        push_u16(&mut list, 2 * (schemes.len() + SIG_RSA_PKCS1.len()) as u16);
        for scheme in schemes.iter().chain(&SIG_RSA_PKCS1) {
            push_u16(&mut list, *scheme);
        }
        push_extension(&mut ext, 0x000d, &list);
        // key_share: a public key in each group, so that no second ClientHello is asked
        // for by a server that will have only the one.
        let point = self.ephemeral_p256.public_key().to_encoded_point(false);
        let point = point.as_bytes();
        let mut share = Vec::with_capacity(110);
        push_u16(&mut share, (36 + 4 + point.len()) as u16);
        push_u16(&mut share, GROUP_X25519);
        push_u16(&mut share, 32);
        share.extend_from_slice(ephemeral_public.as_bytes());
        push_u16(&mut share, GROUP_SECP256R1);
        push_u16(&mut share, point.len() as u16);
        share.extend_from_slice(point);
        push_extension(&mut ext, 0x0033, &share);
        push_u16(&mut body, ext.len() as u16);
        body.extend_from_slice(&ext);

        let message = handshake_message(0x01, &body);
        self.transcript.update(&message);
        let mut record = Vec::with_capacity(5 + message.len());
        record.push(0x16);
        record.extend_from_slice(&[0x03, 0x03]);
        push_u16(&mut record, message.len() as u16);
        record.extend_from_slice(&message);
        self.out.extend_from_slice(&record);
        Ok(())
    }

    fn process_records(&mut self) -> Result<(), TlsError> {
        loop {
            if self.closed || self.inbuf.len() < 5 {
                return Ok(());
            }
            let typ = self.inbuf[0];
            let version = u16::from_be_bytes([self.inbuf[1], self.inbuf[2]]);
            let len = u16::from_be_bytes([self.inbuf[3], self.inbuf[4]]) as usize;
            // Before anything is agreed, some say they speak an older one than they do.
            let early = self.stage == Stage::ServerHello && version == 0x0301;
            if version != 0x0303 && !early {
                return Err(TlsError::BadRecord);
            }
            if len > MAX_RECORD_CIPHERTEXT {
                return Err(TlsError::TooLarge);
            }
            if self.inbuf.len() < 5 + len {
                return Ok(());
            }
            let payload = self.inbuf[5..5 + len].to_vec();
            self.inbuf.drain(..5 + len);
            self.process_record(typ, &payload)?;
        }
    }

    fn process_record(&mut self, typ: u8, payload: &[u8]) -> Result<(), TlsError> {
        if self.older.is_some() {
            return self.older_record(typ, payload);
        }
        match typ {
            // ChangeCipherSpec (middlebox compatibility): must be a single 0x01.
            0x14 => {
                if payload != [0x01] {
                    return Err(TlsError::BadRecord);
                }
                Ok(())
            }
            // Alert in plaintext is only valid before the handshake keys exist.
            0x15 => Err(TlsError::PeerAlert(payload.get(1).copied().unwrap_or(0))),
            // Plaintext handshake: only the ServerHello.
            0x16 => {
                if self.stage != Stage::ServerHello {
                    return Err(TlsError::BadRecord);
                }
                if self.hs_buf.len() + payload.len() > MAX_HANDSHAKE_BYTES {
                    return Err(TlsError::TooLarge);
                }
                self.hs_buf.extend_from_slice(payload);
                self.drain_handshake()?;
                if matches!(self.stage, Stage::Encrypted(_)) && !self.hs_buf.is_empty() {
                    return Err(TlsError::BadHandshake);
                }
                Ok(())
            }
            0x17 => {
                if self.stage == Stage::ServerHello {
                    return Err(TlsError::BadRecord);
                }
                let (inner_type, content) = {
                    let ks = if self.stage == Stage::Done {
                        self.server_app.as_mut()
                    } else {
                        self.server_hs.as_mut()
                    }
                    .ok_or(TlsError::BadHandshake)?;
                    decrypt_record(ks, payload)?
                };
                match inner_type {
                    0x16 => match self.stage {
                        Stage::Done => self.after_handshake(&content),
                        Stage::Encrypted(_) => {
                            if self.hs_buf.len() + content.len() > MAX_HANDSHAKE_BYTES {
                                return Err(TlsError::TooLarge);
                            }
                            self.hs_buf.extend_from_slice(&content);
                            self.drain_handshake()
                        }
                        Stage::ServerHello | Stage::Older => Err(TlsError::BadRecord),
                    },
                    0x17 => {
                        if self.stage != Stage::Done {
                            return Err(TlsError::BadRecord);
                        }
                        if self.app_rx.len() + content.len() > MAX_APP_BYTES {
                            return Err(TlsError::TooLarge);
                        }
                        self.app_rx.extend_from_slice(&content);
                        Ok(())
                    }
                    0x15 => {
                        if content.len() != 2 {
                            return Err(TlsError::BadRecord);
                        }
                        let desc = content[1];
                        if desc == 0 {
                            if self.stage != Stage::Done {
                                return Err(TlsError::PeerAlert(desc));
                            }
                            self.closed = true;
                            Ok(())
                        } else {
                            Err(TlsError::PeerAlert(desc))
                        }
                    }
                    _ => Err(TlsError::BadRecord),
                }
            }
            _ => Err(TlsError::BadRecord),
        }
    }

    fn drain_handshake(&mut self) -> Result<(), TlsError> {
        loop {
            if self.hs_buf.len() < 4 {
                return Ok(());
            }
            let typ = self.hs_buf[0];
            let len = ((self.hs_buf[1] as usize) << 16)
                | ((self.hs_buf[2] as usize) << 8)
                | self.hs_buf[3] as usize;
            if len > MAX_HANDSHAKE_BYTES {
                return Err(TlsError::TooLarge);
            }
            if self.hs_buf.len() < 4 + len {
                return Ok(());
            }
            let raw = self.hs_buf[..4 + len].to_vec();
            self.hs_buf.drain(..4 + len);
            let body = &raw[4..];
            match self.stage {
                Stage::ServerHello => {
                    if typ != 0x02 {
                        return Err(TlsError::BadHandshake);
                    }
                    self.handle_server_hello(body, &raw)?;
                }
                Stage::Older => self.older_message(typ, body, &raw)?,
                Stage::Encrypted(expect) => match expect {
                    HsExpect::EncryptedExtensions => {
                        if typ != 0x08 {
                            return Err(TlsError::BadHandshake);
                        }
                        self.handle_encrypted_extensions(body, &raw)?;
                        self.stage = Stage::Encrypted(HsExpect::Certificate);
                    }
                    HsExpect::Certificate => {
                        if typ != 0x0b {
                            return Err(TlsError::BadHandshake);
                        }
                        self.handle_certificate(body, &raw)?;
                        self.stage = Stage::Encrypted(HsExpect::CertificateVerify);
                    }
                    HsExpect::CertificateVerify => {
                        if typ != 0x0f {
                            return Err(TlsError::BadHandshake);
                        }
                        self.handle_certificate_verify(body, &raw)?;
                        self.stage = Stage::Encrypted(HsExpect::Finished);
                    }
                    HsExpect::Finished => {
                        if typ != 0x14 {
                            return Err(TlsError::BadHandshake);
                        }
                        self.handle_finished(body, &raw)?;
                        self.stage = Stage::Done;
                    }
                },
                Stage::Done => return Err(TlsError::BadHandshake),
            }
        }
    }

    /// The secret shared with the server, from its key in `group`.
    fn agree(&self, group: u16, key: &[u8]) -> Result<[u8; 32], TlsError> {
        let mut out = [0u8; 32];
        match group {
            GROUP_X25519 => {
                let key: [u8; 32] = key.try_into().map_err(|_| TlsError::BadHandshake)?;
                let shared = self.ephemeral.diffie_hellman(&X25519PublicKey::from(key));
                out = shared.to_bytes();
                if out.iter().all(|b| *b == 0) {
                    return Err(TlsError::BadKeyExchange);
                }
            }
            GROUP_SECP256R1 => {
                // Only the whole point, and one that lies on the curve.
                if key.len() != 65 || key[0] != 0x04 {
                    return Err(TlsError::BadHandshake);
                }
                let peer =
                    p256::PublicKey::from_sec1_bytes(key).map_err(|_| TlsError::BadKeyExchange)?;
                let shared = p256::ecdh::diffie_hellman(
                    self.ephemeral_p256.to_nonzero_scalar(),
                    peer.as_affine(),
                );
                out.copy_from_slice(shared.raw_secret_bytes());
            }
            _ => return Err(TlsError::Unsupported),
        }
        Ok(out)
    }

    fn handle_server_hello(&mut self, body: &[u8], raw: &[u8]) -> Result<(), TlsError> {
        let mut r = Reader::new(body);
        if r.u16()? != 0x0303 {
            return Err(TlsError::BadHandshake);
        }
        let random = r.bytes(32)?;
        let random: [u8; 32] = random.try_into().map_err(|_| TlsError::BadHandshake)?;
        let sid = r.vec8()?;
        let suite = r.u16()?;
        if older::SUITES.contains(&suite) {
            if r.u8()? != 0 {
                return Err(TlsError::BadHandshake);
            }
            // They may all be left out.
            let extensions = if r.done() { &[][..] } else { r.vec16()? };
            if !r.done() {
                return Err(TlsError::BadHandshake);
            }
            return self.begin_older(&random, suite, extensions, raw);
        }
        if sid != self.session_id {
            return Err(TlsError::BadHandshake);
        }
        let suite = match suite {
            CIPHER_CHACHA20_POLY1305_SHA256 => Suite::ChaCha20,
            CIPHER_AES_128_GCM_SHA256 => Suite::Aes128,
            _ => return Err(TlsError::Unsupported),
        };
        if r.u8()? != 0 {
            return Err(TlsError::BadHandshake);
        }
        let ext_bytes = r.vec16()?;
        if !r.done() {
            return Err(TlsError::BadHandshake);
        }
        let mut er = Reader::new(ext_bytes);
        let mut version_ok = false;
        let mut shared_bytes: Option<[u8; 32]> = None;
        while er.remaining() > 0 {
            let typ = er.u16()?;
            let data = er.vec16()?;
            match typ {
                0x002b => {
                    if data != [0x03, 0x04] {
                        return Err(TlsError::Unsupported);
                    }
                    version_ok = true;
                }
                0x0033 => {
                    let mut kr = Reader::new(data);
                    let group = kr.u16()?;
                    let key = kr.vec16()?;
                    if !kr.done() {
                        return Err(TlsError::BadHandshake);
                    }
                    shared_bytes = Some(self.agree(group, key)?);
                }
                _ => return Err(TlsError::BadHandshake),
            }
        }
        if !version_ok {
            return Err(TlsError::Unsupported);
        }
        let shared_bytes = shared_bytes.ok_or(TlsError::BadHandshake)?;
        self.transcript.update(raw);
        let zeros = [0u8; 32];
        let empty_hash: [u8; 32] = Sha256::digest([]).into();
        let early_secret = hkdf_extract(&zeros, &zeros);
        let derived = derive_secret(&early_secret, b"derived", &empty_hash)?;
        let handshake_secret = hkdf_extract(&derived, &shared_bytes);
        let hash = transcript_hash(&self.transcript);
        let client_hs_secret = derive_secret(&handshake_secret, b"c hs traffic", &hash)?;
        let server_hs_secret = derive_secret(&handshake_secret, b"s hs traffic", &hash)?;
        self.handshake_secret = handshake_secret;
        self.client_hs_secret = client_hs_secret;
        self.suite = suite;
        self.server_hs = Some(KeySet::from_secret(suite, &server_hs_secret)?);
        self.client_hs = Some(KeySet::from_secret(suite, &client_hs_secret)?);
        let mut server_finished_key = [0u8; 32];
        expand_label(
            &server_hs_secret,
            b"finished",
            b"",
            &mut server_finished_key,
        )?;
        let mut client_finished_key = [0u8; 32];
        expand_label(
            &client_hs_secret,
            b"finished",
            b"",
            &mut client_finished_key,
        )?;
        self.server_finished_key = server_finished_key;
        self.client_finished_key = client_finished_key;
        self.stage = Stage::Encrypted(HsExpect::EncryptedExtensions);
        Ok(())
    }

    fn handle_encrypted_extensions(&mut self, body: &[u8], raw: &[u8]) -> Result<(), TlsError> {
        let mut r = Reader::new(body);
        let ext = r.vec16()?;
        if !r.done() {
            return Err(TlsError::BadHandshake);
        }
        let mut er = Reader::new(ext);
        while er.remaining() > 0 {
            let typ = er.u16()?;
            let _data = er.vec16()?;
            // We never offer early data; a server must not accept it.
            if typ == 0x002a {
                return Err(TlsError::BadHandshake);
            }
        }
        self.transcript.update(raw);
        Ok(())
    }

    fn handle_certificate(&mut self, body: &[u8], raw: &[u8]) -> Result<(), TlsError> {
        let mut r = Reader::new(body);
        let context = r.vec8()?;
        if !context.is_empty() {
            return Err(TlsError::BadHandshake);
        }
        let list = r.vec24()?;
        if !r.done() || list.is_empty() || list.len() > MAX_CERT_LIST_BYTES {
            return Err(TlsError::TooLarge);
        }
        let mut lr = Reader::new(list);
        let mut chain = Vec::new();
        while lr.remaining() > 0 {
            let cert = lr.vec24()?;
            let _ext = lr.vec16()?;
            if cert.is_empty() || chain.len() >= MAX_CHAIN {
                return Err(TlsError::BadCertificate);
            }
            chain.push(cert);
        }
        self.trust_chain(&chain)?;
        self.transcript.update(raw);
        Ok(())
    }

    /// Takes the server's key from its certificates, when those can be believed.
    fn trust_chain(&mut self, chain: &[&[u8]]) -> Result<(), TlsError> {
        if chain.len() > MAX_CHAIN || chain.iter().any(|c| c.is_empty()) {
            return Err(TlsError::BadCertificate);
        }
        let key = match &self.trust {
            Trust::Root { subject, spki } => {
                let anchor = Anchor { subject, spki };
                verify_chain(chain, core::iter::once(anchor), &self.server_name, None)?
            }
            Trust::Anchors(anchors, now) => verify_chain(
                chain,
                anchors.iter().copied(),
                &self.server_name,
                Some(*now),
            )?,
        };
        self.leaf_key = Some(key);
        Ok(())
    }

    /// What a server says when all is agreed: tickets for another time, which are not
    /// used, and that it goes on with new keys.
    fn after_handshake(&mut self, content: &[u8]) -> Result<(), TlsError> {
        self.hs_buf.extend_from_slice(content);
        while let [typ, a, b, c, ..] = self.hs_buf[..] {
            let len = usize::from(a) << 16 | usize::from(b) << 8 | usize::from(c);
            if len > MAX_HANDSHAKE_BYTES {
                return Err(TlsError::TooLarge);
            }
            if self.hs_buf.len() < 4 + len {
                break;
            }
            let message: Vec<u8> = self.hs_buf.drain(..4 + len).collect();
            if typ != KEY_UPDATE {
                continue;
            }
            // The keys change between two records, and not inside one.
            let wants = match message[4..] {
                [wants @ (0 | 1)] if self.hs_buf.is_empty() => wants == 1,
                _ => return Err(TlsError::BadHandshake),
            };
            self.server_secret = next_secret(&self.server_secret)?;
            self.server_app = Some(KeySet::from_secret(self.suite, &self.server_secret)?);
            if wants {
                let ks = self.client_app.as_mut().ok_or(TlsError::Incomplete)?;
                let said = encrypt_record(ks, 0x16, &handshake_message(KEY_UPDATE, &[0]))?;
                self.out.extend_from_slice(&said);
                self.client_secret = next_secret(&self.client_secret)?;
                self.client_app = Some(KeySet::from_secret(self.suite, &self.client_secret)?);
            }
        }
        Ok(())
    }

    fn handle_certificate_verify(&mut self, body: &[u8], raw: &[u8]) -> Result<(), TlsError> {
        let mut r = Reader::new(body);
        let scheme = r.u16()?;
        let sig = r.vec16()?;
        if !r.done() {
            return Err(TlsError::BadHandshake);
        }
        let key = self.leaf_key.as_ref().ok_or(TlsError::BadHandshake)?;
        // Each scheme goes with one kind of key.
        let alg = match (scheme, key) {
            (SIG_ED25519, PublicKey::Ed25519(_)) => SigAlg::Ed25519,
            (SIG_ECDSA_SECP256R1_SHA256, PublicKey::P256(_)) => SigAlg::EcdsaSha256,
            (SIG_ECDSA_SECP384R1_SHA384, PublicKey::P384(_)) => SigAlg::EcdsaSha384,
            (SIG_RSA_PSS_SHA256, PublicKey::Rsa(_)) => SigAlg::PssSha256,
            (SIG_RSA_PSS_SHA384, PublicKey::Rsa(_)) => SigAlg::PssSha384,
            (SIG_RSA_PSS_SHA512, PublicKey::Rsa(_)) => SigAlg::PssSha512,
            _ => return Err(TlsError::Unsupported),
        };
        let hash = transcript_hash(&self.transcript);
        let mut content = Vec::with_capacity(64 + 33 + 1 + 32);
        content.extend_from_slice(&[0x20; 64]);
        content.extend_from_slice(b"TLS 1.3, server CertificateVerify");
        content.push(0);
        content.extend_from_slice(&hash);
        verify_signature(alg, key, &content, sig)?;
        self.transcript.update(raw);
        Ok(())
    }

    fn handle_finished(&mut self, body: &[u8], raw: &[u8]) -> Result<(), TlsError> {
        if body.len() != 32 {
            return Err(TlsError::BadHandshake);
        }
        let hash = transcript_hash(&self.transcript);
        let expected = hmac_sha256(&self.server_finished_key, &hash)?;
        if !constant_time_eq(body, &expected) {
            return Err(TlsError::BadSignature);
        }
        self.transcript.update(raw);
        // Client Finished covers ClientHello..server Finished.
        let hash_after_server = transcript_hash(&self.transcript);
        let verify_data = hmac_sha256(&self.client_finished_key, &hash_after_server)?;
        let client_finished = handshake_message(0x14, &verify_data);
        self.transcript.update(&client_finished);
        let record = {
            let ks = self.client_hs.as_mut().ok_or(TlsError::BadHandshake)?;
            encrypt_record(ks, 0x16, &client_finished)?
        };
        // Middlebox compatibility: a dummy ChangeCipherSpec before the second flight.
        // Right after the ClientHello it belongs only with early data (RFC 8446, D.4),
        // and a strict server may take it amiss there.
        self.out
            .extend_from_slice(&[0x14, 0x03, 0x03, 0x00, 0x01, 0x01]);
        self.out.extend_from_slice(&record);
        // Application traffic secrets cover ClientHello..client Finished.
        let empty_hash: [u8; 32] = Sha256::digest([]).into();
        let zeros = [0u8; 32];
        let derived = derive_secret(&self.handshake_secret, b"derived", &empty_hash)?;
        let master = hkdf_extract(&derived, &zeros);
        // Application traffic secrets cover ClientHello..server Finished.
        let client_secret = derive_secret(&master, b"c ap traffic", &hash_after_server)?;
        let server_secret = derive_secret(&master, b"s ap traffic", &hash_after_server)?;
        self.client_app = Some(KeySet::from_secret(self.suite, &client_secret)?);
        self.server_app = Some(KeySet::from_secret(self.suite, &server_secret)?);
        (self.client_secret, self.server_secret) = (client_secret, server_secret);
        self.handshake_done = true;
        Ok(())
    }
}
