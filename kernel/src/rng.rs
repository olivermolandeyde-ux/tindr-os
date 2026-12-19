// SPDX-License-Identifier: Apache-2.0
//! M14 T5: kernel random bytes for ASLR and `SYS_RANDOM` (D110).
//!
//! The DRBG lives in `zelqa-rng` (ChaCha20 + SHA-256 from reviewed crates).
//! This module owns the global state and mixes the platform entropy: boot
//! arguments and cycle counter at `init`, plus timer/nanoseconds on demand if
//! something asks before `init`. The network stack calls [`reseed`] when a
//! DHCPv4 lease arrives, mixing the interface MAC and lease addresses.

use crate::sync::IrqSpinLock;
use zelqa_rng::Drbg;

struct KernelRng {
    drbg: Option<Drbg>,
}

impl KernelRng {
    const fn new() -> Self {
        Self { drbg: None }
    }
}

static RNG: IrqSpinLock<KernelRng> = IrqSpinLock::new(KernelRng::new());

/// Seeds the generator from boot entropy and the current cycle counter and
/// nanosecond clock. Must be called after `time::init` and before interrupts
/// are enabled so the first seed sees no concurrent callers.
pub fn init(entropy: &[u8]) {
    let mut seed = [0u8; 64];
    let mut n = 0usize;
    let mut push = |bytes: &[u8]| {
        let take = bytes.len().min(seed.len() - n);
        seed[n..n + take].copy_from_slice(&bytes[..take]);
        n += take;
    };
    push(entropy);
    push(&crate::arch::ticks().to_le_bytes());
    push(&crate::time::now().to_le_bytes());
    push(&(crate::smp::current_cpu() as u64).to_le_bytes());
    let mut rng = RNG.lock();
    rng.drbg = Some(Drbg::from_entropy(&seed[..n]));
}

/// Mixes fresh entropy into the running generator (for example a DHCP lease).
/// Before `init` this is just another source for the first seed.
pub fn reseed(entropy: &[u8]) {
    let mut rng = RNG.lock();
    match rng.drbg.as_mut() {
        Some(drbg) => drbg.reseed(entropy),
        None => rng.drbg = Some(Drbg::from_entropy(entropy)),
    }
}

/// Fills `out` with random bytes, initializing the generator from the clocks
/// on first use if `init` has not run yet.
pub fn fill(out: &mut [u8]) {
    let mut rng = RNG.lock();
    if rng.drbg.is_none() {
        let mut seed = [0u8; 24];
        seed[0..8].copy_from_slice(&crate::arch::ticks().to_le_bytes());
        seed[8..16].copy_from_slice(&crate::time::now().to_le_bytes());
        seed[16..24].copy_from_slice(&crate::time::tick_count().to_le_bytes());
        rng.drbg = Some(Drbg::from_entropy(&seed));
    }
    if let Some(drbg) = rng.drbg.as_mut() {
        drbg.fill(out);
    }
}

/// One random 64-bit word for ASLR slides (M14 T6).
pub fn next_u64() -> u64 {
    let mut bytes = [0u8; 8];
    fill(&mut bytes);
    u64::from_le_bytes(bytes)
}
