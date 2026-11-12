// SPDX-License-Identifier: Apache-2.0
//! Deliberate failures for tests. Kept in its own small file so the panic location shown on
//! the (golden-tested) panic screen does not move when other code changes.

/// Panics on purpose (`test=panic`).
pub fn deliberate_panic() -> ! {
    panic!("deliberate panic requested by test=panic")
}
