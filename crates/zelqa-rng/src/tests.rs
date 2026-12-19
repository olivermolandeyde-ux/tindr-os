// SPDX-License-Identifier: Apache-2.0
//! Host tests for the ChaCha20 DRBG (M14 T5).

use crate::Drbg;
use alloc::vec;
use alloc::vec::Vec;
use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher};
use sha2::{Digest, Sha256};

fn fill_bytes(drbg: &mut Drbg, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    drbg.fill(&mut out);
    out
}

#[test]
fn same_seed_gives_the_same_stream() {
    let mut a = Drbg::from_seed(&[7u8; 32]);
    let mut b = Drbg::from_seed(&[7u8; 32]);
    assert_eq!(fill_bytes(&mut a, 257), fill_bytes(&mut b, 257));
}

#[test]
fn different_seeds_differ() {
    let mut a = Drbg::from_seed(&[0u8; 32]);
    let mut b = Drbg::from_seed(&[1u8; 32]);
    let x = fill_bytes(&mut a, 64);
    let y = fill_bytes(&mut b, 64);
    assert_ne!(x, y);
    assert!(x.iter().any(|&v| v != 0));
}

#[test]
fn chunked_and_bulk_fill_match() {
    let mut bulk = Drbg::from_entropy(b"chunking test");
    let mut chunked = Drbg::from_entropy(b"chunking test");
    let all = fill_bytes(&mut bulk, 300);
    let mut joined = Vec::new();
    for len in [0usize, 1, 7, 12, 31, 64, 65, 120] {
        let mut piece = vec![0u8; len];
        chunked.fill(&mut piece);
        joined.extend_from_slice(&piece);
    }
    assert_eq!(all, joined);
}

#[test]
fn next_u64_matches_fill() {
    let mut a = Drbg::from_seed(&[9u8; 32]);
    let mut b = Drbg::from_seed(&[9u8; 32]);
    let mut bytes = [0u8; 8];
    b.fill(&mut bytes);
    assert_eq!(a.next_u64(), u64::from_le_bytes(bytes));
    assert_ne!(a.next_u64(), 0);
}

#[test]
fn reseed_changes_the_stream_and_never_rewinds() {
    let mut drbg = Drbg::from_entropy(b"initial entropy");
    let before = fill_bytes(&mut drbg, 48);
    drbg.reseed(b"dhcp lease material");
    let after = fill_bytes(&mut drbg, 48);
    assert_ne!(before, after);
    // Reseeding with the same bytes must still produce a new stream because the
    // old key/nonce are mixed in.
    drbg.reseed(b"dhcp lease material");
    let again = fill_bytes(&mut drbg, 48);
    assert_ne!(after, again);
    assert_ne!(before, again);
}

#[test]
fn zero_and_large_fills_work() {
    let mut drbg = Drbg::from_seed(&[3u8; 32]);
    drbg.fill(&mut []);
    let large = fill_bytes(&mut drbg, 64 * 1024);
    assert!(large.iter().any(|&v| v != 0));
    let mut seen = [false; 256];
    for &v in &large {
        seen[v as usize] = true;
    }
    assert!(seen.iter().filter(|&&s| s).count() > 240);
}

#[test]
fn derivation_matches_manual_sha256_and_chacha20() {
    let entropy = b"manual check";
    let mut key_hash = Sha256::new();
    key_hash.update(b"ZELQA-RNG-key-v1\0");
    key_hash.update((entropy.len() as u64).to_le_bytes());
    key_hash.update(entropy);
    let key: [u8; 32] = key_hash.finalize().into();
    let mut nonce_hash = Sha256::new();
    nonce_hash.update(b"ZELQA-RNG-nonce-v1\0");
    nonce_hash.update((entropy.len() as u64).to_le_bytes());
    nonce_hash.update(entropy);
    let nonce_hash: [u8; 32] = nonce_hash.finalize().into();
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&nonce_hash[..12]);
    let mut cipher = ChaCha20::new((&key).into(), (&nonce).into());
    let mut expected = [0u8; 96];
    cipher.apply_keystream(&mut expected);
    let mut drbg = Drbg::from_entropy(entropy);
    assert_eq!(fill_bytes(&mut drbg, 96), expected);
}

#[test]
fn debug_output_does_not_leak_key_bytes() {
    let drbg = Drbg::from_seed(&[0xab; 32]);
    let text = alloc::format!("{drbg:?}");
    assert!(text.contains("redacted"));
    assert!(!text.contains("abab"));
}

#[test]
fn random_seeds_and_lengths_never_panic_and_outputs_differ() {
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        state
    };
    for round in 0..2000u32 {
        let mut entropy = [0u8; 32];
        for chunk in entropy.chunks_mut(8) {
            chunk.copy_from_slice(&next().to_le_bytes());
        }
        let mut drbg = Drbg::from_entropy(&entropy[..(round as usize) % 33]);
        let len = (next() % 1500) as usize;
        let first = fill_bytes(&mut drbg, len);
        let second = fill_bytes(&mut drbg, len);
        if len >= 32 {
            assert_ne!(first, second);
            assert!(first.iter().any(|&v| v != 0));
        }
        drbg.reseed(&next().to_le_bytes());
        let _ = fill_bytes(&mut drbg, len % 300);
    }
}
