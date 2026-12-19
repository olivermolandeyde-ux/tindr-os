// SPDX-License-Identifier: Apache-2.0
//! M14 T5: ChaCha20-based deterministic random bit generator (`no_std`).
//!
//! The generator is a keystream from the reviewed `chacha20` crate. A seed or
//! entropy blob is expanded into a 32-byte key and a 12-byte nonce with SHA-256
//! over distinct domain strings, and a reseed hashes the old key and nonce with
//! the new entropy so it can never rewind to an earlier stream. The kernel
//! wraps this in `kernel/src/rng.rs` and adds timer, cycle-counter, MAC and
//! DHCP-lease entropy (D110).

#![no_std]

#[cfg(test)]
extern crate alloc;

use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher};
use sha2::{Digest, Sha256};

const KEY_DOMAIN: &[u8] = b"ZELQA-RNG-key-v1\0";
const NONCE_DOMAIN: &[u8] = b"ZELQA-RNG-nonce-v1\0";

/// A ChaCha20 DRBG with a 32-byte key and a 12-byte nonce.
pub struct Drbg {
    key: [u8; 32],
    nonce: [u8; 12],
    cipher: ChaCha20,
}

impl core::fmt::Debug for Drbg {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Drbg")
            .field("key", &"<redacted>")
            .field("nonce", &"<redacted>")
            .finish_non_exhaustive()
    }
}

fn derive(domain: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(domain);
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().into()
}

fn cipher_for(key: &[u8; 32], nonce: &[u8; 12]) -> ChaCha20 {
    ChaCha20::new(key.into(), nonce.into())
}

impl Drbg {
    /// Builds a generator from a 32-byte seed.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self::from_entropy(seed)
    }

    /// Builds a generator from arbitrary entropy bytes. The key and nonce use
    /// different SHA-256 domains, so the same entropy never yields equal parts.
    pub fn from_entropy(entropy: &[u8]) -> Self {
        let key = derive(KEY_DOMAIN, &[entropy]);
        let raw_nonce = derive(NONCE_DOMAIN, &[entropy]);
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&raw_nonce[..12]);
        let cipher = cipher_for(&key, &nonce);
        Self { key, nonce, cipher }
    }

    /// Mixes new entropy into the key and nonce and restarts the keystream.
    /// The old key and nonce are part of the hash, so even reseeding with the
    /// same bytes keeps moving forward instead of repeating a stream.
    pub fn reseed(&mut self, entropy: &[u8]) {
        let old_key = self.key;
        let old_nonce = self.nonce;
        let key = derive(KEY_DOMAIN, &[&old_key, &old_nonce, entropy]);
        let raw_nonce = derive(NONCE_DOMAIN, &[&old_key, &old_nonce, entropy]);
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&raw_nonce[..12]);
        self.key = key;
        self.nonce = nonce;
        self.cipher = cipher_for(&key, &nonce);
    }

    /// Fills `out` with keystream bytes.
    pub fn fill(&mut self, out: &mut [u8]) {
        self.cipher.apply_keystream(out);
    }

    /// Returns the next 64 random bits (little endian).
    pub fn next_u64(&mut self) -> u64 {
        let mut bytes = [0u8; 8];
        self.fill(&mut bytes);
        u64::from_le_bytes(bytes)
    }
}

#[cfg(test)]
mod tests;
