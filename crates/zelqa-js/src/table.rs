// SPDX-License-Identifier: Apache-2.0
//! Finds things in a list by what they are: an open table of places in a list that is
//! kept elsewhere. Used for names, large objects and `Map`.

use alloc::vec::Vec;

const GONE: u32 = u32::MAX;

/// Places in a list, by the hash of what stands there.
#[derive(Debug, Default, Clone)]
pub struct Table {
    /// 0 for none, [`GONE`] for one taken out, else the place and one.
    slots: Vec<u32>,
    /// Slots that are not 0.
    used: usize,
    live: usize,
}

impl Table {
    /// The place of what has this hash and `same`.
    pub fn find(&self, hash: u32, mut same: impl FnMut(u32) -> bool) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut at = hash as usize & mask;
        loop {
            match self.slots[at] {
                0 => return None,
                GONE => {}
                found if same(found - 1) => return Some(found - 1),
                _ => {}
            }
            at = (at + 1) & mask;
        }
    }

    /// Takes in a place that is not there yet. `hash_of` tells the hash of those that
    /// are, for when they are spread anew.
    pub fn insert(&mut self, hash: u32, place: u32, hash_of: impl Fn(u32) -> u32) {
        if (self.used + 1) * 4 > self.slots.len() * 3 {
            let size = ((self.live + 1) * 2).next_power_of_two().max(8);
            let old = core::mem::replace(&mut self.slots, alloc::vec![0; size]);
            self.used = self.live;
            for slot in old {
                if slot != 0 && slot != GONE {
                    self.put(hash_of(slot - 1), slot);
                }
            }
        }
        if self.put(hash, place + 1) {
            self.used += 1;
        }
        self.live += 1;
    }

    /// Whether the slot taken had never been used.
    fn put(&mut self, hash: u32, slot: u32) -> bool {
        let mask = self.slots.len() - 1;
        let mut at = hash as usize & mask;
        while self.slots[at] != 0 && self.slots[at] != GONE {
            at = (at + 1) & mask;
        }
        let new = self.slots[at] == 0;
        self.slots[at] = slot;
        new
    }

    pub fn remove(&mut self, hash: u32, place: u32) {
        if self.slots.is_empty() {
            return;
        }
        let mask = self.slots.len() - 1;
        let mut at = hash as usize & mask;
        while self.slots[at] != 0 {
            if self.slots[at] == place + 1 {
                self.slots[at] = GONE;
                self.live -= 1;
                return;
            }
            at = (at + 1) & mask;
        }
    }

    pub fn clear(&mut self) {
        *self = Table::default();
    }
}

/// Spreads a number well.
pub fn mix(n: u32) -> u32 {
    let n = (n ^ (n >> 16)).wrapping_mul(0x45d9_f3b5);
    let n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n ^ (n >> 16)
}
