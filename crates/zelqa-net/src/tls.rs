// SPDX-License-Identifier: Apache-2.0
//! TLS 1.3 client protocol logic (RFC 8446).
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

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::{Signature as EdSignature, VerifyingKey as EdVerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::ecdsa::Signature as P256Signature;
use p256::ecdsa::VerifyingKey as P256VerifyingKey;
use p256::ecdsa::signature::DigestVerifier;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

/// TLS 1.3 cipher suite `TLS_CHACHA20_POLY1305_SHA256`.
pub const CIPHER_CHACHA20_POLY1305_SHA256: u16 = 0x1303;
/// Supported group `x25519`.
pub const GROUP_X25519: u16 = 0x001d;
/// Signature scheme `ed25519`.
pub const SIG_ED25519: u16 = 0x0807;
/// Signature scheme `ecdsa_secp256r1_sha256`.
pub const SIG_ECDSA_SECP256R1_SHA256: u16 = 0x0403;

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
    /// The certificate does not cover the requested server name.
    HostnameMismatch,
    /// A CertificateVerify or Finished signature did not verify.
    BadSignature,
    /// The X25519 key exchange produced an invalid shared secret.
    BadKeyExchange,
    /// AEAD authentication failed on a record.
    Decrypt,
    /// The server sent a fatal alert or closed during the handshake.
    PeerAlert,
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
            TlsError::HostnameMismatch => "certificate does not match the server name",
            TlsError::BadSignature => "TLS signature did not verify",
            TlsError::BadKeyExchange => "invalid key exchange shared secret",
            TlsError::Decrypt => "TLS record authentication failed",
            TlsError::PeerAlert => "TLS peer sent an alert",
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
// DER and X.509 (only the parts a TLS server certificate needs)

type DerTlv<'a> = (u8, &'a [u8], &'a [u8]);

struct DerReader<'a> {
    data: &'a [u8],
}

impl<'a> DerReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        DerReader { data }
    }

    /// Reads one DER TLV: `(tag, raw bytes including header, value bytes)`.
    fn next(&mut self) -> Result<Option<DerTlv<'a>>, TlsError> {
        if self.data.is_empty() {
            return Ok(None);
        }
        let tag = self.data[0];
        if tag & 0x1f == 0x1f {
            return Err(TlsError::BadCertificate);
        }
        if self.data.len() < 2 {
            return Err(TlsError::BadCertificate);
        }
        let first = self.data[1];
        let (len, header) = if first < 0x80 {
            (first as usize, 2usize)
        } else {
            let n = (first & 0x7f) as usize;
            if n == 0 || n > 4 || self.data.len() < 2 + n {
                return Err(TlsError::BadCertificate);
            }
            if self.data[2] == 0 {
                return Err(TlsError::BadCertificate);
            }
            let mut v = 0usize;
            for &b in &self.data[2..2 + n] {
                v = v
                    .checked_mul(256)
                    .and_then(|x| x.checked_add(b as usize))
                    .ok_or(TlsError::BadCertificate)?;
            }
            if v < 0x80 {
                return Err(TlsError::BadCertificate);
            }
            (v, 2 + n)
        };
        let end = header.checked_add(len).ok_or(TlsError::BadCertificate)?;
        if end > self.data.len() {
            return Err(TlsError::BadCertificate);
        }
        let raw = &self.data[..end];
        let value = &self.data[header..end];
        self.data = &self.data[end..];
        Ok(Some((tag, raw, value)))
    }

    fn expect(&mut self, tag: u8) -> Result<&'a [u8], TlsError> {
        match self.next()? {
            Some((t, _, v)) if t == tag => Ok(v),
            _ => Err(TlsError::BadCertificate),
        }
    }
}

const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_PRIME256V1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1d, 0x11];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SigAlg {
    Ed25519,
    EcdsaP256Sha256,
}

/// A public key extracted from a SubjectPublicKeyInfo.
#[derive(Clone)]
pub(crate) enum PublicKey {
    Ed25519([u8; 32]),
    P256([u8; 65]),
}

impl core::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            PublicKey::Ed25519(_) => f.write_str("PublicKey::Ed25519"),
            PublicKey::P256(_) => f.write_str("PublicKey::P256"),
        }
    }
}

impl PublicKey {
    fn alg(&self) -> SigAlg {
        match self {
            PublicKey::Ed25519(_) => SigAlg::Ed25519,
            PublicKey::P256(_) => SigAlg::EcdsaP256Sha256,
        }
    }
}

fn parse_signature_algorithm(value: &[u8]) -> Result<SigAlg, TlsError> {
    let mut r = DerReader::new(value);
    let oid = r.expect(0x06)?;
    let alg = if oid == OID_ED25519 {
        SigAlg::Ed25519
    } else if oid == OID_ECDSA_SHA256 {
        SigAlg::EcdsaP256Sha256
    } else {
        return Err(TlsError::BadCertificate);
    };
    // Parameters are optional for Ed25519 and absent/NULL for ECDSA.
    if let Some((tag, _, _)) = r.next()?
        && tag != 0x05
    {
        return Err(TlsError::BadCertificate);
    }
    if r.next()?.is_some() {
        return Err(TlsError::BadCertificate);
    }
    Ok(alg)
}

fn parse_spki(value: &[u8]) -> Result<PublicKey, TlsError> {
    let mut outer = DerReader::new(value);
    let alg_id = outer.expect(0x30)?;
    let bit_string = outer.expect(0x03)?;
    if outer.next()?.is_some() {
        return Err(TlsError::BadCertificate);
    }
    if bit_string.is_empty() || bit_string[0] != 0 {
        return Err(TlsError::BadCertificate);
    }
    let key_bits = &bit_string[1..];
    let mut alg = DerReader::new(alg_id);
    let oid = alg.expect(0x06)?;
    if oid == OID_ED25519 {
        if key_bits.len() != 32 {
            return Err(TlsError::BadCertificate);
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(key_bits);
        Ok(PublicKey::Ed25519(key))
    } else if oid == OID_EC_PUBLIC_KEY {
        let curve = alg.expect(0x06)?;
        if curve != OID_PRIME256V1 {
            return Err(TlsError::BadCertificate);
        }
        if key_bits.len() != 65 || key_bits[0] != 0x04 {
            return Err(TlsError::BadCertificate);
        }
        // Validate the point now so a malformed key can never reach verification.
        P256VerifyingKey::from_sec1_bytes(key_bits).map_err(|_| TlsError::BadCertificate)?;
        let mut key = [0u8; 65];
        key.copy_from_slice(key_bits);
        Ok(PublicKey::P256(key))
    } else {
        Err(TlsError::BadCertificate)
    }
}

/// The parts of a certificate that the client checks.
#[derive(Debug)]
pub(crate) struct ParsedCertificate<'a> {
    pub(crate) tbs_raw: &'a [u8],
    pub(crate) sig_alg: SigAlg,
    pub(crate) signature: &'a [u8],
    pub(crate) spki: PublicKey,
    pub(crate) dns_names: Vec<String>,
}

/// Parses a DER certificate and extracts its TBS bytes, signature, public key
/// and DNS subject alternative names.
pub(crate) fn parse_certificate(der: &[u8]) -> Result<ParsedCertificate<'_>, TlsError> {
    let mut top = DerReader::new(der);
    let cert = top.expect(0x30)?;
    if top.next()?.is_some() {
        return Err(TlsError::BadCertificate);
    }
    let mut c = DerReader::new(cert);
    let tbs_raw = match c.next()? {
        Some((0x30, raw, _)) => raw,
        _ => return Err(TlsError::BadCertificate),
    };
    let tbs_value = {
        // Re-read the TBS value slice from the raw bytes.
        let mut r = DerReader::new(tbs_raw);
        r.expect(0x30)?
    };
    let sig_alg_value = c.expect(0x30)?;
    let sig_alg = parse_signature_algorithm(sig_alg_value)?;
    let sig_bits = c.expect(0x03)?;
    if c.next()?.is_some() {
        return Err(TlsError::BadCertificate);
    }
    if sig_bits.is_empty() || sig_bits[0] != 0 {
        return Err(TlsError::BadCertificate);
    }
    let signature = &sig_bits[1..];

    let mut t = DerReader::new(tbs_value);
    // Optional explicit version [0].
    if let Some((0xa0, _, _)) = t.next()? {
    } else {
        return parse_tbs_after_version(tbs_value, tbs_raw, sig_alg, signature, 0);
    }
    parse_tbs_after_version(tbs_value, tbs_raw, sig_alg, signature, 1)
}

fn parse_tbs_after_version<'a>(
    tbs_value: &'a [u8],
    tbs_raw: &'a [u8],
    sig_alg: SigAlg,
    signature: &'a [u8],
    skip: usize,
) -> Result<ParsedCertificate<'a>, TlsError> {
    let mut t = DerReader::new(tbs_value);
    if skip > 0 {
        t.expect(0xa0)?;
    }
    // serialNumber, signature algorithm, issuer, validity, subject.
    t.expect(0x02)?;
    t.expect(0x30)?;
    t.expect(0x30)?;
    t.expect(0x30)?;
    t.expect(0x30)?;
    let spki_value = t.expect(0x30)?;
    let spki = parse_spki(spki_value)?;
    let mut dns_names = Vec::new();
    while let Some((tag, _, value)) = t.next()? {
        if tag == 0xa3 {
            let mut exts = DerReader::new(value);
            let seq = exts.expect(0x30)?;
            if exts.next()?.is_some() {
                return Err(TlsError::BadCertificate);
            }
            let mut list = DerReader::new(seq);
            while let Some((tag, _, ext)) = list.next()? {
                if tag != 0x30 {
                    return Err(TlsError::BadCertificate);
                }
                let mut er = DerReader::new(ext);
                let oid = er.expect(0x06)?;
                let mut next = er.next()?.ok_or(TlsError::BadCertificate)?;
                if next.0 == 0x01 {
                    next = er.next()?.ok_or(TlsError::BadCertificate)?;
                }
                if next.0 != 0x04 {
                    return Err(TlsError::BadCertificate);
                }
                if oid == OID_SUBJECT_ALT_NAME {
                    parse_san(next.2, &mut dns_names)?;
                }
                if er.next()?.is_some() {
                    return Err(TlsError::BadCertificate);
                }
            }
        }
    }
    Ok(ParsedCertificate {
        tbs_raw,
        sig_alg,
        signature,
        spki,
        dns_names,
    })
}

fn parse_san(value: &[u8], out: &mut Vec<String>) -> Result<(), TlsError> {
    let mut outer = DerReader::new(value);
    let seq = outer.expect(0x30)?;
    if outer.next()?.is_some() {
        return Err(TlsError::BadCertificate);
    }
    let mut names = DerReader::new(seq);
    while let Some((tag, _, name)) = names.next()? {
        // dNSName is context-specific primitive tag 2.
        if tag == 0x82 {
            let text = core::str::from_utf8(name).map_err(|_| TlsError::BadCertificate)?;
            if text.is_empty() || text.len() > 253 {
                return Err(TlsError::BadCertificate);
            }
            out.push(text.to_string());
        }
    }
    Ok(())
}

/// Verifies a signature with a public key over `msg`.
pub(crate) fn verify_signature(
    alg: SigAlg,
    key: &PublicKey,
    msg: &[u8],
    sig: &[u8],
) -> Result<(), TlsError> {
    match (alg, key) {
        (SigAlg::Ed25519, PublicKey::Ed25519(bytes)) => {
            if sig.len() != 64 {
                return Err(TlsError::BadSignature);
            }
            let key = EdVerifyingKey::from_bytes(bytes).map_err(|_| TlsError::BadCertificate)?;
            let mut sig_bytes = [0u8; 64];
            sig_bytes.copy_from_slice(sig);
            let sig = EdSignature::from_bytes(&sig_bytes);
            key.verify_strict(msg, &sig)
                .map_err(|_| TlsError::BadSignature)
        }
        (SigAlg::EcdsaP256Sha256, PublicKey::P256(point)) => {
            let key =
                P256VerifyingKey::from_sec1_bytes(point).map_err(|_| TlsError::BadCertificate)?;
            let sig = P256Signature::from_der(sig).map_err(|_| TlsError::BadSignature)?;
            let digest = Sha256::new_with_prefix(msg);
            key.verify_digest(digest, &sig)
                .map_err(|_| TlsError::BadSignature)
        }
        _ => Err(TlsError::BadSignature),
    }
}

/// Matches a host name against a certificate DNS name. A wildcard is only
/// allowed as the whole left-most label (`*.example.test`), matching exactly
/// one label.
pub(crate) fn hostname_matches(pattern: &str, host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || host.ends_with('.') {
        return false;
    }
    let p = pattern.as_bytes();
    let h = host.as_bytes();
    if p == h || p.eq_ignore_ascii_case(h) {
        return true;
    }
    if let Some(rest) = p.strip_prefix(b"*.")
        && !rest.is_empty()
        && rest.contains(&b'.')
        && !rest.contains(&b'*')
    {
        // A wildcard covers exactly one label to the left of the suffix.
        if let Some(dot) = h.iter().position(|b| *b == b'.')
            && dot > 0
        {
            let suffix = &h[dot + 1..];
            return suffix.eq_ignore_ascii_case(rest);
        }
    }
    false
}

/// A certificate that passed chain and host name checks.
#[derive(Debug, Clone)]
pub(crate) struct VerifiedCert {
    pub(crate) key: PublicKey,
}

/// Verifies `cert_der` as issued by the trusted root `root_der` (which must be
/// self-signed) and checks that it names `hostname`.
pub(crate) fn verify_certificate(
    cert_der: &[u8],
    root_der: &[u8],
    hostname: &str,
) -> Result<VerifiedCert, TlsError> {
    let root = parse_certificate(root_der)?;
    verify_signature(root.sig_alg, &root.spki, root.tbs_raw, root.signature)
        .map_err(|_| TlsError::BadCertificate)?;
    let leaf = parse_certificate(cert_der)?;
    verify_signature(leaf.sig_alg, &root.spki, leaf.tbs_raw, leaf.signature)
        .map_err(|_| TlsError::BadCertificate)?;
    if !leaf
        .dns_names
        .iter()
        .any(|name| hostname_matches(name, hostname))
    {
        return Err(TlsError::HostnameMismatch);
    }
    Ok(VerifiedCert { key: leaf.spki })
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

#[derive(Clone)]
struct KeySet {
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
    fn from_secret(secret: &[u8; 32]) -> Result<Self, TlsError> {
        let mut key = [0u8; 32];
        expand_label(secret, b"key", b"", &mut key)?;
        let mut iv = [0u8; 12];
        expand_label(secret, b"iv", b"", &mut iv)?;
        Ok(KeySet { key, iv, seq: 0 })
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

    fn cipher(&self) -> ChaCha20Poly1305 {
        ChaCha20Poly1305::new(Key::from_slice(&self.key))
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
    let ct = ks
        .cipher()
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &inner,
                aad: &header,
            },
        )
        .map_err(|_| TlsError::Crypto)?;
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
    let plain = ks
        .cipher()
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: payload,
                aad: &header,
            },
        )
        .map_err(|_| TlsError::Decrypt)?;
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
    Done,
}

/// A TLS 1.3 client connection. Create it with [`Client::new`], send what
/// [`Client::take_out`] returns, feed received bytes to [`Client::feed`] and
/// repeat until [`Client::is_handshake_done`] is true.
pub struct Client {
    server_name: String,
    root_cert: Vec<u8>,
    transcript: Sha256,
    ephemeral: StaticSecret,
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
    server_finished_key: [u8; 32],
    client_finished_key: [u8; 32],
    leaf_key: Option<PublicKey>,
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
        if !valid_hostname(server_name) {
            return Err(TlsError::BadCertificate);
        }
        if entropy.is_empty() {
            return Err(TlsError::Crypto);
        }
        // Parse the root now so a bad trust anchor fails before any network I/O.
        let root = parse_certificate(root_cert_der)?;
        verify_signature(root.sig_alg, &root.spki, root.tbs_raw, root.signature)
            .map_err(|_| TlsError::BadCertificate)?;

        let hkdf = Hkdf::<Sha256>::new(None, entropy);
        let mut seed = [0u8; 96];
        hkdf.expand(b"zelqa-tls13-client-v1", &mut seed)
            .map_err(|_| TlsError::Crypto)?;
        let mut client_random = [0u8; 32];
        client_random.copy_from_slice(&seed[0..32]);
        let mut session_id = [0u8; 32];
        session_id.copy_from_slice(&seed[32..64]);
        let mut private = [0u8; 32];
        private.copy_from_slice(&seed[64..96]);
        let ephemeral = StaticSecret::from(private);

        let mut client = Client {
            server_name: server_name.to_string(),
            root_cert: root_cert_der.to_vec(),
            transcript: Sha256::new(),
            ephemeral,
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
            server_finished_key: [0u8; 32],
            client_finished_key: [0u8; 32],
            leaf_key: None,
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
            let record = encrypt_record(ks, 0x17, chunk)?;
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
        let record = encrypt_record(ks, 0x15, &[1, 0])?;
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
        push_u16(&mut body, 2); // cipher suites length (one 2-byte suite)
        push_u16(&mut body, CIPHER_CHACHA20_POLY1305_SHA256);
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
        // supported_versions: TLS 1.3 only
        push_extension(&mut ext, 0x002b, &[0x02, 0x03, 0x04]);
        // supported_groups: x25519
        push_extension(&mut ext, 0x000a, &[0x00, 0x02, 0x00, 0x1d]);
        // signature_algorithms: ed25519, ecdsa_secp256r1_sha256
        push_extension(&mut ext, 0x000d, &[0x00, 0x04, 0x08, 0x07, 0x04, 0x03]);
        // key_share: x25519 public key
        let mut share = Vec::with_capacity(40);
        push_u16(&mut share, 36);
        push_u16(&mut share, GROUP_X25519);
        push_u16(&mut share, 32);
        share.extend_from_slice(ephemeral_public.as_bytes());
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
        // Middlebox compatibility: one dummy ChangeCipherSpec after ClientHello.
        self.out
            .extend_from_slice(&[0x14, 0x03, 0x03, 0x00, 0x01, 0x01]);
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
            if version != 0x0303 {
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
        match typ {
            // ChangeCipherSpec (middlebox compatibility): must be a single 0x01.
            0x14 => {
                if payload != [0x01] {
                    return Err(TlsError::BadRecord);
                }
                Ok(())
            }
            // Alert in plaintext is only valid before the handshake keys exist.
            0x15 => Err(TlsError::PeerAlert),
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
                if self.stage != Stage::ServerHello && !self.hs_buf.is_empty() {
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
                    0x16 => {
                        match self.stage {
                            Stage::Done => {
                                // Post-handshake message (NewSessionTicket): accepted and ignored.
                                Ok(())
                            }
                            Stage::Encrypted(_) => {
                                if self.hs_buf.len() + content.len() > MAX_HANDSHAKE_BYTES {
                                    return Err(TlsError::TooLarge);
                                }
                                self.hs_buf.extend_from_slice(&content);
                                self.drain_handshake()
                            }
                            Stage::ServerHello => Err(TlsError::BadRecord),
                        }
                    }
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
                                return Err(TlsError::PeerAlert);
                            }
                            self.closed = true;
                            Ok(())
                        } else {
                            Err(TlsError::PeerAlert)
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

    fn handle_server_hello(&mut self, body: &[u8], raw: &[u8]) -> Result<(), TlsError> {
        let mut r = Reader::new(body);
        if r.u16()? != 0x0303 {
            return Err(TlsError::BadHandshake);
        }
        r.bytes(32)?; // server random
        let sid = r.vec8()?;
        if sid != self.session_id {
            return Err(TlsError::BadHandshake);
        }
        if r.u16()? != CIPHER_CHACHA20_POLY1305_SHA256 {
            return Err(TlsError::Unsupported);
        }
        if r.u8()? != 0 {
            return Err(TlsError::BadHandshake);
        }
        let ext_bytes = r.vec16()?;
        if !r.done() {
            return Err(TlsError::BadHandshake);
        }
        let mut er = Reader::new(ext_bytes);
        let mut version_ok = false;
        let mut peer_key: Option<[u8; 32]> = None;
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
                    if kr.u16()? != GROUP_X25519 {
                        return Err(TlsError::Unsupported);
                    }
                    let key = kr.vec16()?;
                    if !kr.done() || key.len() != 32 {
                        return Err(TlsError::BadHandshake);
                    }
                    let mut k = [0u8; 32];
                    k.copy_from_slice(key);
                    peer_key = Some(k);
                }
                _ => return Err(TlsError::BadHandshake),
            }
        }
        if !version_ok {
            return Err(TlsError::Unsupported);
        }
        let peer_key = peer_key.ok_or(TlsError::BadHandshake)?;
        let shared = self
            .ephemeral
            .diffie_hellman(&X25519PublicKey::from(peer_key));
        let shared_bytes = shared.to_bytes();
        if shared_bytes.iter().all(|b| *b == 0) {
            return Err(TlsError::BadKeyExchange);
        }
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
        self.server_hs = Some(KeySet::from_secret(&server_hs_secret)?);
        self.client_hs = Some(KeySet::from_secret(&client_hs_secret)?);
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
        let cert = lr.vec24()?;
        let _ext = lr.vec16()?;
        if cert.is_empty() {
            return Err(TlsError::BadCertificate);
        }
        // Validate the remaining entries' framing too.
        while lr.remaining() > 0 {
            let _next = lr.vec24()?;
            let _ext = lr.vec16()?;
        }
        let verified = verify_certificate(cert, &self.root_cert, &self.server_name)?;
        self.leaf_key = Some(verified.key);
        self.transcript.update(raw);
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
        let alg = match scheme {
            SIG_ED25519 => SigAlg::Ed25519,
            SIG_ECDSA_SECP256R1_SHA256 => SigAlg::EcdsaP256Sha256,
            _ => return Err(TlsError::Unsupported),
        };
        if key.alg() != alg {
            return Err(TlsError::BadSignature);
        }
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
        self.out.extend_from_slice(&record);
        // Application traffic secrets cover ClientHello..client Finished.
        let empty_hash: [u8; 32] = Sha256::digest([]).into();
        let zeros = [0u8; 32];
        let derived = derive_secret(&self.handshake_secret, b"derived", &empty_hash)?;
        let master = hkdf_extract(&derived, &zeros);
        // Application traffic secrets cover ClientHello..server Finished.
        let client_secret = derive_secret(&master, b"c ap traffic", &hash_after_server)?;
        let server_secret = derive_secret(&master, b"s ap traffic", &hash_after_server)?;
        self.client_app = Some(KeySet::from_secret(&client_secret)?);
        self.server_app = Some(KeySet::from_secret(&server_secret)?);
        self.handshake_done = true;
        Ok(())
    }
}
