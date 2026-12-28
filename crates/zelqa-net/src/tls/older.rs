// SPDX-License-Identifier: Apache-2.0
//! The handshake and records of TLS 1.2 (RFC 5246), for servers that have nothing newer.
//!
//! Only what is still held to be safe: keys agreed anew for each connection (ECDHE, RFC
//! 8422) and sealed records (AES-128-GCM, RFC 5288, and ChaCha20-Poly1305, RFC 7905),
//! the master secret bound to the whole handshake where the server can (RFC 7627). A
//! server that has 1.3 and is made to say it has not is found out (RFC 8446, 4.1.3).

use super::*;

pub const ECDHE_ECDSA_AES_128_GCM: u16 = 0xc02b;
pub const ECDHE_RSA_AES_128_GCM: u16 = 0xc02f;
pub const ECDHE_RSA_CHACHA20: u16 = 0xcca8;
pub const ECDHE_ECDSA_CHACHA20: u16 = 0xcca9;
/// The suites of 1.2 the client offers, after those of 1.3.
pub(super) const SUITES: [u16; 4] = [
    ECDHE_ECDSA_CHACHA20,
    ECDHE_RSA_CHACHA20,
    ECDHE_ECDSA_AES_128_GCM,
    ECDHE_RSA_AES_128_GCM,
];

const EXT_EC_POINT_FORMATS: u16 = 0x000b;
const EXT_EXTENDED_MASTER_SECRET: u16 = 0x0017;
const EXT_RENEGOTIATION_INFO: u16 = 0xff01;
/// The end of the random bytes of a server that would have spoken a newer version.
const DOWNGRADED: [&[u8]; 2] = [b"DOWNGRD\x01", b"DOWNGRD\x00"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Expect {
    Certificate,
    KeyExchange,
    Done,
    /// The server's word that it now seals what it sends.
    Change,
    Finished,
}

/// What is known of the handshake so far.
pub(super) struct Older {
    pub expect: Expect,
    server_random: [u8; 32],
    /// The suite signs with ECDSA (or Ed25519) and not with RSA.
    ecdsa: bool,
    extended: bool,
    shared: [u8; 32],
    master: [u8; 48],
    /// The server has asked who the client is.
    asked: bool,
}

impl Drop for Older {
    fn drop(&mut self) {
        self.shared.fill(0);
        self.master.fill(0);
    }
}

/// `P_SHA256` of RFC 5246, section 5.
fn prf(secret: &[u8], label: &[u8], seed: &[&[u8]], out: &mut [u8]) -> Result<(), TlsError> {
    let mac = |parts: &[&[u8]]| -> Result<[u8; 32], TlsError> {
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(secret).map_err(|_| TlsError::Crypto)?;
        for part in parts {
            mac.update(part);
        }
        Ok(mac.finalize().into_bytes().into())
    };
    let seed = [&[label], seed].concat().concat();
    let mut a = mac(&[&seed])?;
    for part in out.chunks_mut(32) {
        let block = mac(&[&a, &seed])?;
        part.copy_from_slice(&block[..part.len()]);
        a = mac(&[&a])?;
    }
    Ok(())
}

/// The keys each side seals with: the client's and the server's.
fn keys(
    suite: Suite,
    master: &[u8; 48],
    client_random: &[u8; 32],
    server_random: &[u8; 32],
) -> Result<(KeySet, KeySet), TlsError> {
    let (key, iv) = match suite {
        Suite::ChaCha20 => (32, 12),
        Suite::Aes128 => (16, 4),
    };
    let mut block = [0u8; 88];
    let block = &mut block[..2 * (key + iv)];
    prf(
        master,
        b"key expansion",
        &[server_random, client_random],
        block,
    )?;
    let set = |which: usize| {
        let mut set = KeySet {
            suite,
            key: [0; 32],
            iv: [0; 12],
            seq: 0,
        };
        set.key[..key].copy_from_slice(&block[which * key..][..key]);
        set.iv[..iv].copy_from_slice(&block[2 * key + which * iv..][..iv]);
        set
    };
    Ok((set(0), set(1)))
}

/// The nonce of a record; with AES a part of it goes along, and here that is its number.
fn nonce_of(ks: &KeySet, sent: Option<&[u8]>) -> Result<[u8; 12], TlsError> {
    match ks.suite {
        Suite::ChaCha20 => ks.nonce(),
        Suite::Aes128 => {
            let mut nonce = ks.iv;
            nonce[4..].copy_from_slice(sent.unwrap_or(&ks.seq.to_be_bytes()));
            Ok(nonce)
        }
    }
}

fn about(seq: u64, typ: u8, len: usize) -> [u8; 13] {
    let mut aad = [0u8; 13];
    aad[..8].copy_from_slice(&seq.to_be_bytes());
    aad[8..11].copy_from_slice(&[typ, 3, 3]);
    aad[11..].copy_from_slice(&(len as u16).to_be_bytes());
    aad
}

/// A sealed record, with its header.
pub(super) fn seal(ks: &mut KeySet, typ: u8, content: &[u8]) -> Result<Vec<u8>, TlsError> {
    if content.len() > MAX_RECORD_PLAINTEXT || ks.seq == u64::MAX {
        return Err(TlsError::TooLarge);
    }
    let nonce = nonce_of(ks, None)?;
    let aad = about(ks.seq, typ, content.len());
    let payload = Payload {
        msg: content,
        aad: &aad,
    };
    let sealed = ks.seal(&nonce, payload)?;
    let number = ks.seq.to_be_bytes();
    let number = match ks.suite {
        Suite::ChaCha20 => &[][..],
        Suite::Aes128 => &number,
    };
    ks.seq += 1;
    let mut out = alloc::vec![typ, 3, 3];
    push_u16(&mut out, (number.len() + sealed.len()) as u16);
    out.extend_from_slice(number);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// What is in a sealed record of kind `typ`.
pub(super) fn open(ks: &mut KeySet, typ: u8, payload: &[u8]) -> Result<Vec<u8>, TlsError> {
    let head = match ks.suite {
        Suite::ChaCha20 => 0,
        Suite::Aes128 => 8,
    };
    if payload.len() < head + 16 || ks.seq == u64::MAX {
        return Err(TlsError::BadRecord);
    }
    let (sent, sealed) = payload.split_at(head);
    let nonce = nonce_of(ks, Some(sent).filter(|s| !s.is_empty()))?;
    let aad = about(ks.seq, typ, sealed.len() - 16);
    let plain = ks.open(
        &nonce,
        Payload {
            msg: sealed,
            aad: &aad,
        },
    )?;
    ks.seq += 1;
    Ok(plain)
}

/// What the client says of itself for such a server, among its other extensions.
pub(super) fn push_extensions(ext: &mut Vec<u8>) {
    push_extension(ext, EXT_EC_POINT_FORMATS, &[1, 0]);
    push_extension(ext, EXT_EXTENDED_MASTER_SECRET, &[]);
    push_extension(ext, EXT_RENEGOTIATION_INFO, &[0]);
}

impl Client {
    /// The answer of a server that has chosen 1.2: its random, its suite, and what of the
    /// extensions it goes along with.
    pub(super) fn begin_older(
        &mut self,
        random: &[u8; 32],
        suite: u16,
        extensions: &[u8],
        raw: &[u8],
    ) -> Result<(), TlsError> {
        if DOWNGRADED.contains(&&random[24..]) {
            return Err(TlsError::BadHandshake);
        }
        self.suite = match suite {
            ECDHE_ECDSA_CHACHA20 | ECDHE_RSA_CHACHA20 => Suite::ChaCha20,
            ECDHE_ECDSA_AES_128_GCM | ECDHE_RSA_AES_128_GCM => Suite::Aes128,
            _ => return Err(TlsError::Unsupported),
        };
        let mut extended = false;
        let mut r = Reader::new(extensions);
        while r.remaining() > 0 {
            let typ = r.u16()?;
            let data = r.vec16()?;
            match typ {
                EXT_EXTENDED_MASTER_SECRET => extended = true,
                // Nothing has been agreed before, so there is nothing to show for it.
                EXT_RENEGOTIATION_INFO if data != [0] => return Err(TlsError::BadHandshake),
                _ => {}
            }
        }
        self.transcript.update(raw);
        self.older = Some(Older {
            expect: Expect::Certificate,
            server_random: *random,
            ecdsa: matches!(suite, ECDHE_ECDSA_CHACHA20 | ECDHE_ECDSA_AES_128_GCM),
            extended,
            shared: [0; 32],
            master: [0; 48],
            asked: false,
        });
        self.stage = Stage::Older;
        Ok(())
    }

    /// One message of the handshake.
    pub(super) fn older_message(
        &mut self,
        typ: u8,
        body: &[u8],
        raw: &[u8],
    ) -> Result<(), TlsError> {
        let expect = self.older.as_ref().ok_or(TlsError::BadHandshake)?.expect;
        let next = match (expect, typ) {
            (Expect::Certificate, 0x0b) => {
                let mut r = Reader::new(body);
                let list = r.vec24()?;
                if !r.done() || list.is_empty() || list.len() > MAX_CERT_LIST_BYTES {
                    return Err(TlsError::TooLarge);
                }
                let mut r = Reader::new(list);
                let mut chain = Vec::new();
                while r.remaining() > 0 {
                    chain.push(r.vec24()?);
                }
                self.trust_chain(&chain)?;
                Expect::KeyExchange
            }
            (Expect::KeyExchange, 0x0c) => {
                self.older_key_exchange(body)?;
                Expect::Done
            }
            (Expect::Done, 0x0d) => {
                if let Some(older) = &mut self.older {
                    older.asked = true;
                }
                Expect::Done
            }
            (Expect::Done, 0x0e) if body.is_empty() => {
                self.transcript.update(raw);
                self.older_answer()?;
                return Ok(());
            }
            // A ticket for another time, which is not used.
            (Expect::Change, 0x04) => Expect::Change,
            (Expect::Finished, 0x14) => {
                self.older_finished(body)?;
                return Ok(());
            }
            _ => return Err(TlsError::BadHandshake),
        };
        self.transcript.update(raw);
        if let Some(older) = &mut self.older {
            older.expect = next;
        }
        Ok(())
    }

    /// The server's key for this connection, signed with that of its certificate.
    fn older_key_exchange(&mut self, body: &[u8]) -> Result<(), TlsError> {
        let mut r = Reader::new(body);
        // A curve by its name: the only kind there is.
        if r.u8()? != 3 {
            return Err(TlsError::Unsupported);
        }
        let group = r.u16()?;
        let point = r.vec8()?;
        let said = &body[..body.len() - r.remaining()];
        let scheme = r.u16()?;
        let signature = r.vec16()?;
        if !r.done() {
            return Err(TlsError::BadHandshake);
        }
        let older = self.older.as_ref().ok_or(TlsError::BadHandshake)?;
        let key = self.leaf_key.as_ref().ok_or(TlsError::BadHandshake)?;
        let is_rsa = matches!(key, PublicKey::Rsa(_));
        if is_rsa == older.ecdsa {
            return Err(TlsError::BadHandshake);
        }
        // With this version the hash does not follow from the curve.
        let alg = match scheme {
            SIG_ED25519 => SigAlg::Ed25519,
            SIG_ECDSA_SECP256R1_SHA256 => SigAlg::EcdsaSha256,
            SIG_ECDSA_SECP384R1_SHA384 => SigAlg::EcdsaSha384,
            SIG_RSA_PSS_SHA256 => SigAlg::PssSha256,
            SIG_RSA_PSS_SHA384 => SigAlg::PssSha384,
            SIG_RSA_PSS_SHA512 => SigAlg::PssSha512,
            0x0401 => SigAlg::RsaSha256,
            0x0501 => SigAlg::RsaSha384,
            0x0601 => SigAlg::RsaSha512,
            _ => return Err(TlsError::Unsupported),
        };
        let signed = [&self.client_random[..], &older.server_random, said].concat();
        verify_signature(alg, key, &signed, signature)?;
        let shared = self.agree(group, point)?;
        self.group = group;
        if let Some(older) = &mut self.older {
            older.shared = shared;
        }
        Ok(())
    }

    /// The client's own key, the change to sealed records, and the first of those.
    fn older_answer(&mut self) -> Result<(), TlsError> {
        let mut older = self.older.take().ok_or(TlsError::BadHandshake)?;
        let mut plain = Vec::new();
        if older.asked {
            // It has nothing to show.
            plain.push(handshake_message(0x0b, &[0, 0, 0]));
        }
        let point = self.ephemeral_p256.public_key().to_encoded_point(false);
        let own = X25519PublicKey::from(&self.ephemeral);
        let own: &[u8] = match self.group {
            GROUP_X25519 => own.as_bytes(),
            _ => point.as_bytes(),
        };
        let mut body = alloc::vec![own.len() as u8];
        body.extend_from_slice(own);
        plain.push(handshake_message(0x10, &body));
        for message in &plain {
            self.transcript.update(message);
            self.out.extend_from_slice(&[0x16, 3, 3]);
            push_u16(&mut self.out, message.len() as u16);
            self.out.extend_from_slice(message);
        }
        let randoms = [&self.client_random[..], &older.server_random[..]];
        let whole = transcript_hash(&self.transcript);
        match older.extended {
            true => prf(
                &older.shared,
                b"extended master secret",
                &[&whole],
                &mut older.master,
            )?,
            false => prf(&older.shared, b"master secret", &randoms, &mut older.master)?,
        }
        let (mut client, server) = keys(
            self.suite,
            &older.master,
            &self.client_random,
            &older.server_random,
        )?;
        let mut proof = [0u8; 12];
        prf(&older.master, b"client finished", &[&whole], &mut proof)?;
        let finished = handshake_message(0x14, &proof);
        self.transcript.update(&finished);
        self.out.extend_from_slice(&[0x14, 3, 3, 0, 1, 1]);
        let sealed = seal(&mut client, 0x16, &finished)?;
        self.out.extend_from_slice(&sealed);
        self.client_app = Some(client);
        self.server_app = Some(server);
        older.expect = Expect::Change;
        self.older = Some(older);
        Ok(())
    }

    fn older_finished(&mut self, body: &[u8]) -> Result<(), TlsError> {
        let older = self.older.as_ref().ok_or(TlsError::BadHandshake)?;
        let whole = transcript_hash(&self.transcript);
        let mut proof = [0u8; 12];
        prf(&older.master, b"server finished", &[&whole], &mut proof)?;
        if !constant_time_eq(body, &proof) {
            return Err(TlsError::BadSignature);
        }
        self.stage = Stage::Done;
        self.handshake_done = true;
        Ok(())
    }

    /// One record, from the server's certificate on.
    pub(super) fn older_record(&mut self, typ: u8, payload: &[u8]) -> Result<(), TlsError> {
        let older = self.older.as_mut().ok_or(TlsError::BadHandshake)?;
        let is_sealed = older.expect == Expect::Finished;
        if typ == 0x14 {
            // Nothing may be left half said when the keys change.
            if payload != [1] || older.expect != Expect::Change || !self.hs_buf.is_empty() {
                return Err(TlsError::BadRecord);
            }
            older.expect = Expect::Finished;
            return Ok(());
        }
        let content = match is_sealed {
            true => open(
                self.server_app.as_mut().ok_or(TlsError::BadHandshake)?,
                typ,
                payload,
            )?,
            false => payload.to_vec(),
        };
        match typ {
            0x15 => match content[..] {
                [_, 0] if self.stage == Stage::Done => {
                    self.closed = true;
                    Ok(())
                }
                [_, what] => Err(TlsError::PeerAlert(what)),
                _ => Err(TlsError::BadRecord),
            },
            0x16 if self.stage == Stage::Done => {
                // It would agree anew, and is let be: the connection goes on as it is.
                Ok(())
            }
            0x16 => {
                if self.hs_buf.len() + content.len() > MAX_HANDSHAKE_BYTES {
                    return Err(TlsError::TooLarge);
                }
                self.hs_buf.extend_from_slice(&content);
                self.drain_handshake()
            }
            0x17 if self.stage == Stage::Done => {
                if self.app_rx.len() + content.len() > MAX_APP_BYTES {
                    return Err(TlsError::TooLarge);
                }
                self.app_rx.extend_from_slice(&content);
                Ok(())
            }
            _ => Err(TlsError::BadRecord),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test vector for the PRF with SHA-256 that has gone round among those who make
    /// TLS since 2009.
    #[test]
    fn the_prf_gives_what_others_get() {
        let secret = [
            0x9b, 0xbe, 0x43, 0x6b, 0xa9, 0x40, 0xf0, 0x17, 0xb1, 0x76, 0x52, 0x84, 0x9a, 0x71,
            0xdb, 0x35,
        ];
        let seed = [
            0xa0, 0xba, 0x9f, 0x93, 0x6c, 0xda, 0x31, 0x18, 0x27, 0xa6, 0xf7, 0x96, 0xff, 0xd5,
            0x19, 0x8c,
        ];
        let mut out = [0u8; 100];
        prf(&secret, b"test label", &[&seed], &mut out).unwrap();
        assert_eq!(out[..8], [0xe3, 0xf2, 0x29, 0xba, 0x72, 0x7b, 0xe1, 0x7b]);
        assert_eq!(out[96..], [0x87, 0x34, 0x7b, 0x66]);
    }

    /// A server's first words, with 1.2 and the random bytes given.
    fn hello(random: [u8; 32]) -> Vec<u8> {
        let mut body = alloc::vec![3, 3];
        body.extend_from_slice(&random);
        body.extend_from_slice(&[0, 0xc0, 0x2f, 0]);
        let message = handshake_message(2, &body);
        let mut record = alloc::vec![0x16, 3, 3, 0, message.len() as u8];
        record.extend_from_slice(&message);
        record
    }

    #[test]
    fn a_server_made_to_say_it_has_nothing_newer_is_found_out() {
        let said = |random| {
            let mut client = Client::with_anchors("a.test", &[], 0, b"some bytes").unwrap();
            client.feed(&hello(random))
        };
        assert_eq!(said([9; 32]), Ok(()));
        for end in DOWNGRADED {
            let mut random = [9; 32];
            random[24..].copy_from_slice(end);
            assert_eq!(said(random), Err(TlsError::BadHandshake));
        }
    }

    #[test]
    fn nothing_is_believed_out_of_turn() {
        // The change to sealed records, and data, before there are any keys.
        for record in [&[0x14, 3, 3, 0, 1, 1][..], &[0x17, 3, 3, 0, 1, 1]] {
            let mut client = Client::with_anchors("a.test", &[], 0, b"some bytes").unwrap();
            client.feed(&hello([9; 32])).unwrap();
            assert_eq!(client.feed(record), Err(TlsError::BadRecord));
            assert!(client.write_app(b"x").is_err());
        }
    }

    #[test]
    fn a_record_is_opened_only_as_it_was_sealed() {
        for suite in [Suite::ChaCha20, Suite::Aes128] {
            let (mut one, _) = keys(suite, &[7; 48], &[1; 32], &[2; 32]).unwrap();
            let mut other = one.clone();
            let first = seal(&mut one, 0x17, b"hei").unwrap();
            let second = seal(&mut one, 0x17, b"hei").unwrap();
            assert_ne!(first, second);
            // Out of turn, of another kind, or changed on the way.
            assert!(open(&mut other.clone(), 0x17, &second[5..]).is_err());
            assert!(open(&mut other.clone(), 0x16, &first[5..]).is_err());
            let mut bent = first.clone();
            *bent.last_mut().unwrap() ^= 1;
            assert!(open(&mut other.clone(), 0x17, &bent[5..]).is_err());
            assert!(open(&mut other.clone(), 0x17, &first[5..9]).is_err());
            assert_eq!(open(&mut other, 0x17, &first[5..]).unwrap(), b"hei");
            assert_eq!(open(&mut other, 0x17, &second[5..]).unwrap(), b"hei");
        }
    }
}
