// SPDX-License-Identifier: Apache-2.0
//! X.509 certificates, as much of them as it takes to know who a TLS server is
//! (RFC 5280): DER reading, the public keys and signatures the web uses, and the walk
//! from a server's certificate up to a root that is trusted beforehand.
//!
//! What is not understood is refused: a critical extension without a meaning here,
//! name constraints on the way, an algorithm that is not listed.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use ed25519_dalek::{Signature as EdSignature, VerifyingKey as EdVerifyingKey};
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use p256::ecdsa::{Signature as P256Signature, VerifyingKey as P256VerifyingKey};
use p384::ecdsa::{Signature as P384Signature, VerifyingKey as P384VerifyingKey};
use rsa::{BigUint, Pkcs1v15Sign, Pss, RsaPublicKey};
use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::tls::TlsError;

/// The longest way from a server's certificate to a root that is walked.
const MAX_DEPTH: usize = 8;

type DerTlv<'a> = (u8, &'a [u8], &'a [u8]);

pub(crate) struct DerReader<'a> {
    data: &'a [u8],
}

impl<'a> DerReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        DerReader { data }
    }

    /// Reads one DER TLV: `(tag, raw bytes including header, value bytes)`.
    fn next(&mut self) -> Result<Option<DerTlv<'a>>, TlsError> {
        if self.data.is_empty() {
            return Ok(None);
        }
        let tag = self.data[0];
        if tag & 0x1f == 0x1f || self.data.len() < 2 {
            return Err(TlsError::BadCertificate);
        }
        let first = self.data[1];
        let (len, header) = if first < 0x80 {
            (first as usize, 2usize)
        } else {
            let n = (first & 0x7f) as usize;
            if n == 0 || n > 4 || self.data.len() < 2 + n || self.data[2] == 0 {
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

    fn any(&mut self) -> Result<DerTlv<'a>, TlsError> {
        self.next()?.ok_or(TlsError::BadCertificate)
    }

    fn done(&self) -> bool {
        self.data.is_empty()
    }
}

const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_PRIME256V1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_SECP384R1: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const OID_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_RSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const OID_RSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
const OID_RSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
const OID_SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1d, 0x11];
const OID_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
const OID_NAME_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x1e];
const OID_CERTIFICATE_POLICIES: &[u8] = &[0x55, 0x1d, 0x20];
const OID_EXT_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
const OID_SERVER_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];

/// How a signature is made: the kind of key and the hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SigAlg {
    Ed25519,
    EcdsaSha256,
    EcdsaSha384,
    RsaSha256,
    RsaSha384,
    RsaSha512,
    /// RSA with PSS, which TLS 1.3 uses in the handshake.
    PssSha256,
    PssSha384,
    PssSha512,
}

/// A public key extracted from a SubjectPublicKeyInfo.
#[derive(Clone)]
pub(crate) enum PublicKey {
    Ed25519([u8; 32]),
    P256([u8; 65]),
    P384([u8; 97]),
    Rsa(RsaPublicKey),
}

impl core::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            PublicKey::Ed25519(_) => "PublicKey::Ed25519",
            PublicKey::P256(_) => "PublicKey::P256",
            PublicKey::P384(_) => "PublicKey::P384",
            PublicKey::Rsa(_) => "PublicKey::Rsa",
        })
    }
}

fn parse_signature_algorithm(value: &[u8]) -> Result<SigAlg, TlsError> {
    let mut r = DerReader::new(value);
    let oid = r.expect(0x06)?;
    let alg = match oid {
        OID_ED25519 => SigAlg::Ed25519,
        OID_ECDSA_SHA256 => SigAlg::EcdsaSha256,
        OID_ECDSA_SHA384 => SigAlg::EcdsaSha384,
        OID_RSA_SHA256 => SigAlg::RsaSha256,
        OID_RSA_SHA384 => SigAlg::RsaSha384,
        OID_RSA_SHA512 => SigAlg::RsaSha512,
        _ => return Err(TlsError::BadCertificate),
    };
    // Parameters are absent, or NULL.
    if let Some((tag, _, _)) = r.next()?
        && tag != 0x05
    {
        return Err(TlsError::BadCertificate);
    }
    if !r.done() {
        return Err(TlsError::BadCertificate);
    }
    Ok(alg)
}

/// The key in the value of a SubjectPublicKeyInfo.
pub(crate) fn parse_spki(value: &[u8]) -> Result<PublicKey, TlsError> {
    let mut outer = DerReader::new(value);
    let alg_id = outer.expect(0x30)?;
    let bit_string = outer.expect(0x03)?;
    if !outer.done() || bit_string.first() != Some(&0) {
        return Err(TlsError::BadCertificate);
    }
    let key_bits = &bit_string[1..];
    let mut alg = DerReader::new(alg_id);
    let bad = |_| TlsError::BadCertificate;
    match alg.expect(0x06)? {
        OID_ED25519 => {
            let key = <[u8; 32]>::try_from(key_bits).map_err(|_| TlsError::BadCertificate)?;
            Ok(PublicKey::Ed25519(key))
        }
        OID_EC_PUBLIC_KEY => match alg.expect(0x06)? {
            OID_PRIME256V1 => {
                // Checked now, so a point that is none never reaches verification.
                P256VerifyingKey::from_sec1_bytes(key_bits).map_err(bad)?;
                let key = <[u8; 65]>::try_from(key_bits).map_err(|_| TlsError::BadCertificate)?;
                Ok(PublicKey::P256(key))
            }
            OID_SECP384R1 => {
                P384VerifyingKey::from_sec1_bytes(key_bits).map_err(bad)?;
                let key = <[u8; 97]>::try_from(key_bits).map_err(|_| TlsError::BadCertificate)?;
                Ok(PublicKey::P384(key))
            }
            _ => Err(TlsError::BadCertificate),
        },
        OID_RSA => {
            let mut bits = DerReader::new(key_bits);
            let mut numbers = DerReader::new(bits.expect(0x30)?);
            let n = numbers.expect(0x02)?;
            let e = numbers.expect(0x02)?;
            if !bits.done() || !numbers.done() || n.len() < 256 || n.len() > 513 {
                return Err(TlsError::BadCertificate);
            }
            RsaPublicKey::new(BigUint::from_bytes_be(n), BigUint::from_bytes_be(e))
                .map(PublicKey::Rsa)
                .map_err(|_| TlsError::BadCertificate)
        }
        _ => Err(TlsError::BadCertificate),
    }
}

/// Verifies `sig` over `msg` with `key`, made the way `alg` says.
pub(crate) fn verify_signature(
    alg: SigAlg,
    key: &PublicKey,
    msg: &[u8],
    sig: &[u8],
) -> Result<(), TlsError> {
    fn bad<E>(_: E) -> TlsError {
        TlsError::BadSignature
    }
    let digest = || -> Vec<u8> {
        match alg {
            SigAlg::EcdsaSha384 | SigAlg::RsaSha384 | SigAlg::PssSha384 => {
                Sha384::digest(msg).to_vec()
            }
            SigAlg::RsaSha512 | SigAlg::PssSha512 => Sha512::digest(msg).to_vec(),
            _ => Sha256::digest(msg).to_vec(),
        }
    };
    match (alg, key) {
        (SigAlg::Ed25519, PublicKey::Ed25519(bytes)) => {
            let key = EdVerifyingKey::from_bytes(bytes).map_err(|_| TlsError::BadCertificate)?;
            let sig = EdSignature::from_slice(sig).map_err(bad)?;
            key.verify_strict(msg, &sig).map_err(bad)
        }
        (SigAlg::EcdsaSha256 | SigAlg::EcdsaSha384, PublicKey::P256(point)) => {
            let key =
                P256VerifyingKey::from_sec1_bytes(point).map_err(|_| TlsError::BadCertificate)?;
            let sig = P256Signature::from_der(sig).map_err(bad)?;
            key.verify_prehash(&digest(), &sig).map_err(bad)
        }
        (SigAlg::EcdsaSha256 | SigAlg::EcdsaSha384, PublicKey::P384(point)) => {
            let key =
                P384VerifyingKey::from_sec1_bytes(point).map_err(|_| TlsError::BadCertificate)?;
            let sig = P384Signature::from_der(sig).map_err(bad)?;
            key.verify_prehash(&digest(), &sig).map_err(bad)
        }
        (SigAlg::RsaSha256, PublicKey::Rsa(key)) => key
            .verify(Pkcs1v15Sign::new::<Sha256>(), &digest(), sig)
            .map_err(bad),
        (SigAlg::RsaSha384, PublicKey::Rsa(key)) => key
            .verify(Pkcs1v15Sign::new::<Sha384>(), &digest(), sig)
            .map_err(bad),
        (SigAlg::RsaSha512, PublicKey::Rsa(key)) => key
            .verify(Pkcs1v15Sign::new::<Sha512>(), &digest(), sig)
            .map_err(bad),
        (SigAlg::PssSha256, PublicKey::Rsa(key)) => key
            .verify(Pss::new::<Sha256>(), &digest(), sig)
            .map_err(bad),
        (SigAlg::PssSha384, PublicKey::Rsa(key)) => key
            .verify(Pss::new::<Sha384>(), &digest(), sig)
            .map_err(bad),
        (SigAlg::PssSha512, PublicKey::Rsa(key)) => key
            .verify(Pss::new::<Sha512>(), &digest(), sig)
            .map_err(bad),
        _ => Err(TlsError::BadSignature),
    }
}

/// The parts of a certificate that are looked at.
#[derive(Debug)]
pub(crate) struct ParsedCertificate<'a> {
    pub(crate) tbs_raw: &'a [u8],
    pub(crate) sig_alg: SigAlg,
    pub(crate) signature: &'a [u8],
    pub(crate) issuer: &'a [u8],
    pub(crate) subject: &'a [u8],
    pub(crate) spki_raw: &'a [u8],
    pub(crate) spki: PublicKey,
    pub(crate) dns_names: Vec<String>,
    /// Seconds since 1970 between which it holds.
    pub(crate) not_before: u64,
    pub(crate) not_after: u64,
    /// It may sign other certificates, with at most this many authorities under it.
    pub(crate) authority: Option<u32>,
    /// Its key may not sign certificates, or it may not speak for a server.
    pub(crate) may_not_sign: bool,
    pub(crate) not_for_servers: bool,
    pub(crate) constrains_names: bool,
}

/// `YYMMDDHHMMSSZ` or `YYYYMMDDHHMMSSZ` as seconds since 1970; earlier times are 0.
fn parse_time(tag: u8, value: &[u8]) -> Result<u64, TlsError> {
    let year_digits = match tag {
        0x17 => 2,
        0x18 => 4,
        _ => return Err(TlsError::BadCertificate),
    };
    if value.len() != year_digits + 11 || value.last() != Some(&b'Z') {
        return Err(TlsError::BadCertificate);
    }
    let number = |from: usize, len: usize| -> Result<i64, TlsError> {
        value[from..from + len].iter().try_fold(0i64, |n, &d| {
            d.is_ascii_digit()
                .then(|| n * 10 + i64::from(d - b'0'))
                .ok_or(TlsError::BadCertificate)
        })
    };
    let mut year = number(0, year_digits)?;
    if year_digits == 2 {
        year += if year < 50 { 2000 } else { 1900 };
    }
    let field = |i: usize| number(year_digits + 2 * i, 2);
    let (month, day) = (field(0)?, field(1)?);
    let (hour, minute, second) = (field(2)?, field(3)?, field(4)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return Err(TlsError::BadCertificate);
    }
    // Days since 1970 by the civil calendar, counting years from March.
    let y = if month <= 2 { year - 1 } else { year };
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days =
        y.div_euclid(400) * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second.min(59);
    Ok(u64::try_from(seconds).unwrap_or(0))
}

/// Parses a DER certificate.
pub(crate) fn parse_certificate(der: &[u8]) -> Result<ParsedCertificate<'_>, TlsError> {
    let mut top = DerReader::new(der);
    let cert = top.expect(0x30)?;
    if !top.done() {
        return Err(TlsError::BadCertificate);
    }
    let mut c = DerReader::new(cert);
    let (tag, tbs_raw, tbs_value) = c.any()?;
    if tag != 0x30 {
        return Err(TlsError::BadCertificate);
    }
    let sig_alg = parse_signature_algorithm(c.expect(0x30)?)?;
    let sig_bits = c.expect(0x03)?;
    if !c.done() || sig_bits.first() != Some(&0) {
        return Err(TlsError::BadCertificate);
    }

    let mut t = DerReader::new(tbs_value);
    let (mut tag, _, _) = t.any()?;
    // The version stands first when it is not 1; then comes the serial number.
    if tag == 0xa0 {
        tag = t.any()?.0;
    }
    if tag != 0x02 {
        return Err(TlsError::BadCertificate);
    }
    t.expect(0x30)?;
    let issuer = t.expect(0x30)?;
    let mut validity = DerReader::new(t.expect(0x30)?);
    let (tag, _, value) = validity.any()?;
    let not_before = parse_time(tag, value)?;
    let (tag, _, value) = validity.any()?;
    let not_after = parse_time(tag, value)?;
    let subject = t.expect(0x30)?;
    let spki_raw = t.expect(0x30)?;
    let mut parsed = ParsedCertificate {
        tbs_raw,
        sig_alg,
        signature: &sig_bits[1..],
        issuer,
        subject,
        spki_raw,
        spki: parse_spki(spki_raw)?,
        dns_names: Vec::new(),
        not_before,
        not_after,
        authority: None,
        may_not_sign: false,
        not_for_servers: false,
        constrains_names: false,
    };
    while let Some((tag, _, value)) = t.next()? {
        if tag == 0xa3 {
            parse_extensions(value, &mut parsed)?;
        }
    }
    Ok(parsed)
}

fn parse_extensions(value: &[u8], into: &mut ParsedCertificate<'_>) -> Result<(), TlsError> {
    let mut outer = DerReader::new(value);
    let mut list = DerReader::new(outer.expect(0x30)?);
    if !outer.done() {
        return Err(TlsError::BadCertificate);
    }
    while let Some((tag, _, ext)) = list.next()? {
        if tag != 0x30 {
            return Err(TlsError::BadCertificate);
        }
        let mut er = DerReader::new(ext);
        let oid = er.expect(0x06)?;
        let (mut tag, _, mut body) = er.any()?;
        let mut critical = false;
        if tag == 0x01 {
            critical = body != [0];
            (tag, _, body) = er.any()?;
        }
        if tag != 0x04 || !er.done() {
            return Err(TlsError::BadCertificate);
        }
        match oid {
            OID_SUBJECT_ALT_NAME => parse_san(body, &mut into.dns_names)?,
            OID_BASIC_CONSTRAINTS => {
                let mut r = DerReader::new(body);
                let mut seq = DerReader::new(r.expect(0x30)?);
                if let Some((0x01, _, ca)) = seq.next()?
                    && ca != [0]
                {
                    let under = match seq.next()? {
                        Some((0x02, _, [n])) => u32::from(*n),
                        Some(_) => return Err(TlsError::BadCertificate),
                        None => u32::MAX,
                    };
                    into.authority = Some(under);
                }
            }
            OID_KEY_USAGE => {
                // The sixth bit from the top says that the key may sign certificates.
                let mut r = DerReader::new(body);
                let bits = r.expect(0x03)?;
                into.may_not_sign = bits.get(1).is_none_or(|b| b & 0x04 == 0);
            }
            OID_EXT_KEY_USAGE => {
                let mut r = DerReader::new(body);
                let mut uses = DerReader::new(r.expect(0x30)?);
                let mut server = false;
                while let Some((_, _, oid)) = uses.next()? {
                    server |= oid == OID_SERVER_AUTH;
                }
                into.not_for_servers = !server;
            }
            OID_NAME_CONSTRAINTS => into.constrains_names = true,
            OID_CERTIFICATE_POLICIES => {}
            _ if critical => return Err(TlsError::BadCertificate),
            _ => {}
        }
    }
    Ok(())
}

fn parse_san(value: &[u8], out: &mut Vec<String>) -> Result<(), TlsError> {
    let mut outer = DerReader::new(value);
    let mut names = DerReader::new(outer.expect(0x30)?);
    if !outer.done() {
        return Err(TlsError::BadCertificate);
    }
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

/// Matches a host name against a certificate DNS name. A wildcard is only
/// allowed as the whole left-most label (`*.example.test`), matching exactly
/// one label.
pub(crate) fn hostname_matches(pattern: &str, host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || host.ends_with('.') {
        return false;
    }
    if pattern.eq_ignore_ascii_case(host) {
        return true;
    }
    if let Some(rest) = pattern.strip_prefix("*.")
        && rest.contains('.')
        && !rest.contains('*')
        && let Some((label, suffix)) = host.split_once('.')
    {
        return !label.is_empty() && suffix.eq_ignore_ascii_case(rest);
    }
    false
}

/// A root that is trusted beforehand: the values, without their outer headers, of its
/// subject and its SubjectPublicKeyInfo.
#[derive(Debug, Clone, Copy)]
pub struct Anchor<'a> {
    pub subject: &'a [u8],
    pub spki: &'a [u8],
}

/// The anchor that a root certificate (DER) stands for.
pub fn anchor_of(der: &[u8]) -> Result<Anchor<'_>, TlsError> {
    let root = parse_certificate(der)?;
    Ok(Anchor {
        subject: root.subject,
        spki: root.spki_raw,
    })
}

/// Checks that `chain`, the server's certificate first and then those it sent along,
/// names `host`, holds at `now` (seconds since 1970) and leads to one of `anchors`.
/// Gives the server's key.
pub(crate) fn verify_chain<'a>(
    chain: &[&[u8]],
    anchors: impl Iterator<Item = Anchor<'a>> + Clone,
    host: &str,
    now: Option<u64>,
) -> Result<PublicKey, TlsError> {
    let (&first, rest) = chain.split_first().ok_or(TlsError::BadCertificate)?;
    let leaf = parse_certificate(first)?;
    if !leaf
        .dns_names
        .iter()
        .any(|name| hostname_matches(name, host))
    {
        return Err(TlsError::HostnameMismatch);
    }
    let holds =
        |c: &ParsedCertificate<'_>| now.is_none_or(|now| c.not_before <= now && now <= c.not_after);
    if !holds(&leaf) {
        return Err(TlsError::Expired);
    }
    if leaf.not_for_servers {
        return Err(TlsError::BadCertificate);
    }
    // What came along and cannot be read is left out: it may not be needed.
    let mut others: Vec<ParsedCertificate<'_>> = rest
        .iter()
        .filter_map(|der| parse_certificate(der).ok())
        .collect();
    let key = leaf.spki.clone();
    let mut current = leaf;
    for depth in 0..MAX_DEPTH {
        let signed_by = |key: &PublicKey| {
            verify_signature(current.sig_alg, key, current.tbs_raw, current.signature).is_ok()
        };
        let trusted = anchors
            .clone()
            .filter(|a| a.subject == current.issuer)
            .any(|a| parse_spki(a.spki).is_ok_and(|k| signed_by(&k)));
        if trusted {
            return Ok(key);
        }
        let next = others.iter().position(|c| {
            c.subject == current.issuer
                && c.authority.is_some_and(|under| under as usize >= depth)
                && !c.may_not_sign
                && !c.not_for_servers
                && !c.constrains_names
                && holds(c)
                && signed_by(&c.spki)
        });
        match next {
            Some(at) => current = others.swap_remove(at),
            None => break,
        }
    }
    Err(TlsError::UnknownIssuer)
}
