// SPDX-License-Identifier: Apache-2.0
//! Per-Task ledger: a table of handles, the rights on each, and a resource budget.
//!
//! A handle is an index plus a generation. Closing a slot bumps the generation, so a
//! handle that was copied aside no longer resolves. Rights only ever shrink: duplicating
//! a handle cannot add a right the original did not have. The budget caps how many gates
//! a Task may create and how many bytes of shared memory it may own (D56).
#![no_std]

#[cfg(test)]
extern crate std;

/// Send messages on a gate.
pub const SEND: u32 = 1 << 0;
/// Receive messages on a gate.
pub const RECV: u32 = 1 << 1;
/// Reply to a call on a gate.
pub const REPLY: u32 = 1 << 2;
/// Move the handle to another Task.
pub const GRANT: u32 = 1 << 3;
/// Map a shared-memory object into this Task's address space.
pub const MAP: u32 = 1 << 4;
/// Read the bytes of a shared-memory object.
pub const READ: u32 = 1 << 5;
/// Write the bytes of a shared-memory object.
pub const WRITE: u32 = 1 << 6;
/// Map a device BAR window into this Task's address space (M7).
pub const MMIO: u32 = 1 << 7;
/// Bind a device interrupt to a Gate (M7).
pub const IRQ: u32 = 1 << 8;

/// Slots in one Task's table.
pub const MAX_SLOTS: usize = 32;
/// Gates one Task may create.
pub const MAX_GATES: u32 = 32;
/// Shared-memory bytes one Task may create.
pub const MAX_MEMORY: u64 = 64 * 1024 * 1024;
/// DMA bytes one Task may have allocated at once: room for a network card's firmware.
pub const MAX_DMA: u64 = 8 * 1024 * 1024;

/// What a handle refers to. The kernel owns the object; the ledger only names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Gate,
    Memory,
    Device,
    /// A network socket owned by one Task (M13 T6).
    Socket,
    /// A file granted to one Task by the file picker (M14 T4).
    File,
    /// The screen's framebuffer.
    Display,
}

/// A kernel object named by a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectId {
    pub kind: ObjectKind,
    pub id: u32,
}

/// Rights carried by one handle. Unknown bits are rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights(u32);

impl Rights {
    pub const EMPTY: Self = Self(0);

    /// Builds a rights word. Bits outside the known set are refused.
    pub const fn new(bits: u32) -> Option<Self> {
        if bits & !Self::ALL.0 == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    pub const ALL: Self = Self(SEND | RECV | REPLY | GRANT | MAP | READ | WRITE | MMIO | IRQ);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, need: Self) -> bool {
        self.0 & need.0 == need.0
    }

    /// `self` with only the bits that are also in `limit`.
    pub const fn intersection(self, limit: Self) -> Self {
        Self(self.0 & limit.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// A capability. Zero is never a live handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle(u64);

impl Handle {
    pub const NULL: Self = Self(0);

    /// Packs an index and a generation. A generation of 0 is not a handle.
    pub const fn new(index: u32, generation: u32) -> Option<Self> {
        if generation == 0 || index as usize >= MAX_SLOTS {
            None
        } else {
            Some(Self(((generation as u64) << 32) | index as u64))
        }
    }

    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    pub const fn is_null(self) -> bool {
        self.0 == 0
    }

    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Decodes a raw word from a syscall register. Anything that is not a packed
    /// handle becomes [`Handle::NULL`], which every lookup rejects.
    pub const fn from_raw(raw: u64) -> Self {
        let index = raw as u32;
        let generation = (raw >> 32) as u32;
        match Self::new(index, generation) {
            Some(h) if h.0 == raw => h,
            _ => Self::NULL,
        }
    }
}

/// Why a ledger operation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The handle is null, stale, or out of range.
    BadHandle,
    /// The handle is live but lacks a required right.
    Denied,
    /// The table, the gate budget, or the memory budget is full.
    Exhausted,
    /// A duplicate asked for a right the original does not have.
    NotSubset,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    generation: u32,
    live: bool,
    rights: Rights,
    object: ObjectId,
}

impl Slot {
    const fn empty() -> Self {
        Self {
            generation: 0,
            live: false,
            rights: Rights::EMPTY,
            object: ObjectId {
                kind: ObjectKind::Gate,
                id: 0,
            },
        }
    }
}

/// One Task's handles and the resources it has created.
#[derive(Clone, Debug)]
pub struct Ledger {
    slots: [Slot; MAX_SLOTS],
    gates: u32,
    memory: u64,
    dma: u64,
}

impl Default for Ledger {
    fn default() -> Self {
        Self::new()
    }
}

impl Ledger {
    pub const fn new() -> Self {
        Self {
            slots: [Slot::empty(); MAX_SLOTS],
            gates: 0,
            memory: 0,
            dma: 0,
        }
    }

    pub const fn gates_created(&self) -> u32 {
        self.gates
    }

    pub const fn memory_bytes(&self) -> u64 {
        self.memory
    }

    pub const fn dma_bytes(&self) -> u64 {
        self.dma
    }

    /// How many handles are live.
    pub fn live(&self) -> usize {
        self.slots.iter().filter(|s| s.live).count()
    }

    /// Inserts `object` with `rights` and returns the new handle.
    pub fn mint(&mut self, object: ObjectId, rights: Rights) -> Result<Handle, Error> {
        let index = self
            .slots
            .iter()
            .position(|s| !s.live)
            .ok_or(Error::Exhausted)?;
        let slot = &mut self.slots[index];
        let generation = slot.generation.wrapping_add(1).max(1);
        slot.generation = generation;
        slot.live = true;
        slot.rights = rights;
        slot.object = object;
        Handle::new(index as u32, generation).ok_or(Error::BadHandle)
    }

    /// Resolves `handle` if it is live and carries every right in `need`.
    pub fn lookup(&self, handle: Handle, need: Rights) -> Result<(ObjectId, Rights), Error> {
        let slot = self.slot(handle)?;
        if !slot.rights.contains(need) {
            return Err(Error::Denied);
        }
        Ok((slot.object, slot.rights))
    }

    /// A new handle for the same object with `rights`, which must be a subset.
    pub fn duplicate(&mut self, handle: Handle, rights: Rights) -> Result<Handle, Error> {
        let (object, have) = self.lookup(handle, Rights::EMPTY)?;
        if !have.contains(rights) {
            return Err(Error::NotSubset);
        }
        self.mint(object, rights)
    }

    /// Drops a live handle and returns the object it named.
    pub fn close(&mut self, handle: Handle) -> Result<ObjectId, Error> {
        let index = self.index(handle)?;
        let slot = &mut self.slots[index];
        let object = slot.object;
        slot.live = false;
        slot.rights = Rights::EMPTY;
        slot.generation = slot.generation.wrapping_add(1);
        Ok(object)
    }

    /// Closes every live handle and reports each object it named. The kernel
    /// calls this when a Task ends so its references and budgets are released.
    pub fn close_all(&mut self, mut on_close: impl FnMut(ObjectId, Rights)) {
        for slot in self.slots.iter_mut() {
            if slot.live {
                let object = slot.object;
                let rights = slot.rights;
                slot.live = false;
                slot.rights = Rights::EMPTY;
                slot.generation = slot.generation.wrapping_add(1);
                on_close(object, rights);
            }
        }
    }

    /// Removes a handle that has `need` (typically [`GRANT`]) so it can move.
    pub fn take(&mut self, handle: Handle, need: Rights) -> Result<(ObjectId, Rights), Error> {
        let (object, rights) = self.lookup(handle, need)?;
        let _ = self.close(handle)?;
        Ok((object, rights))
    }

    /// The rights of the first live handle to an object of `kind`.
    pub fn rights_of_kind(&self, kind: ObjectKind) -> Option<Rights> {
        self.slots
            .iter()
            .find(|s| s.live && s.object.kind == kind)
            .map(|s| s.rights)
    }

    /// True when [`Self::mint`] can take a slot.
    pub fn has_room(&self) -> bool {
        self.slots.iter().any(|s| !s.live)
    }

    /// How many handles are live. Tests use this to tell a restored capability
    /// from one that was dropped on the floor.
    pub fn live_handles(&self) -> usize {
        self.slots.iter().filter(|s| s.live).count()
    }

    /// True when a live handle names `object`.
    pub fn names(&self, object: ObjectId) -> bool {
        self.slots.iter().any(|s| s.live && s.object == object)
    }

    /// Gives back one gate charge. The kernel calls this when creation fails
    /// after [`Self::charge_gate`], and when the object's last reference is dropped.
    pub fn refund_gate(&mut self) {
        self.gates = self.gates.saturating_sub(1);
    }

    /// Gives back `bytes` of memory budget. Same rules as [`Self::refund_gate`].
    pub fn refund_memory(&mut self, bytes: u64) {
        self.memory = self.memory.saturating_sub(bytes);
    }

    /// Counts one live gate against the budget. The charge is refunded if creation
    /// fails, or when that gate's last reference is dropped.
    pub fn charge_gate(&mut self) -> Result<(), Error> {
        if self.gates >= MAX_GATES {
            return Err(Error::Exhausted);
        }
        self.gates += 1;
        Ok(())
    }

    /// Counts `bytes` of shared memory against the budget.
    pub fn charge_memory(&mut self, bytes: u64) -> Result<(), Error> {
        let next = self.memory.saturating_add(bytes);
        if bytes == 0 || next > MAX_MEMORY {
            return Err(Error::Exhausted);
        }
        self.memory = next;
        Ok(())
    }

    /// Gives back `bytes` of DMA budget.
    pub fn refund_dma(&mut self, bytes: u64) {
        self.dma = self.dma.saturating_sub(bytes);
    }

    /// Counts `bytes` of physically contiguous DMA memory against the budget.
    pub fn charge_dma(&mut self, bytes: u64) -> Result<(), Error> {
        let next = self.dma.saturating_add(bytes);
        if bytes == 0 || next > MAX_DMA {
            return Err(Error::Exhausted);
        }
        self.dma = next;
        Ok(())
    }

    fn index(&self, handle: Handle) -> Result<usize, Error> {
        if handle.is_null() {
            return Err(Error::BadHandle);
        }
        let index = handle.index() as usize;
        if index >= MAX_SLOTS {
            return Err(Error::BadHandle);
        }
        let slot = &self.slots[index];
        if !slot.live || slot.generation != handle.generation() {
            return Err(Error::BadHandle);
        }
        Ok(index)
    }

    fn slot(&self, handle: Handle) -> Result<&Slot, Error> {
        Ok(&self.slots[self.index(handle)?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn gate(id: u32) -> ObjectId {
        ObjectId {
            kind: ObjectKind::Gate,
            id,
        }
    }

    fn mem(id: u32) -> ObjectId {
        ObjectId {
            kind: ObjectKind::Memory,
            id,
        }
    }

    #[test]
    fn mint_lookup_close_and_stale_generation() {
        let mut ledger = Ledger::new();
        let rights = Rights::new(SEND | RECV).unwrap();
        let handle = ledger.mint(gate(7), rights).unwrap();
        assert!(!handle.is_null());
        assert_eq!(
            ledger.lookup(handle, Rights::new(SEND).unwrap()).unwrap().0,
            gate(7)
        );
        assert_eq!(
            ledger.lookup(handle, Rights::new(MAP).unwrap()),
            Err(Error::Denied)
        );
        assert_eq!(ledger.close(handle).unwrap(), gate(7));
        assert_eq!(ledger.lookup(handle, Rights::EMPTY), Err(Error::BadHandle));
        let again = ledger.mint(gate(8), rights).unwrap();
        assert_ne!(
            again, handle,
            "the generation must change when the slot is reused"
        );
        assert_eq!(ledger.lookup(handle, Rights::EMPTY), Err(Error::BadHandle));
    }

    #[test]
    fn duplicate_cannot_gain_rights_and_take_removes_the_original() {
        let mut ledger = Ledger::new();
        let full = Rights::new(MAP | READ | GRANT).unwrap();
        let handle = ledger.mint(mem(1), full).unwrap();
        assert_eq!(
            ledger.duplicate(handle, Rights::new(MAP | WRITE).unwrap()),
            Err(Error::NotSubset)
        );
        let child = ledger
            .duplicate(handle, Rights::new(MAP | READ).unwrap())
            .unwrap();
        assert!(ledger.lookup(child, Rights::new(GRANT).unwrap()).is_err());
        let (object, rights) = ledger.take(handle, Rights::new(GRANT).unwrap()).unwrap();
        assert_eq!(object, mem(1));
        assert!(rights.contains(Rights::new(GRANT).unwrap()));
        assert_eq!(ledger.lookup(handle, Rights::EMPTY), Err(Error::BadHandle));
        assert!(ledger.lookup(child, Rights::new(READ).unwrap()).is_ok());
    }

    #[test]
    fn budgets_stop_at_the_cap() {
        let mut ledger = Ledger::new();
        for _ in 0..MAX_GATES {
            ledger.charge_gate().unwrap();
        }
        assert_eq!(ledger.charge_gate(), Err(Error::Exhausted));
        assert_eq!(ledger.charge_memory(0), Err(Error::Exhausted));
        ledger.charge_memory(MAX_MEMORY).unwrap();
        assert_eq!(ledger.charge_memory(1), Err(Error::Exhausted));
        ledger.refund_gate();
        ledger.charge_gate().unwrap();
        ledger.refund_memory(MAX_MEMORY);
        ledger.charge_memory(4096).unwrap();
        ledger.charge_dma(4096).unwrap();
        assert_eq!(ledger.charge_dma(MAX_DMA), Err(Error::Exhausted));
        ledger.refund_dma(4096);
        ledger.charge_dma(MAX_DMA).unwrap();
        assert_eq!(ledger.dma_bytes(), MAX_DMA);
        assert!(ledger.has_room());
        assert_eq!(ledger.live_handles(), 0);
    }

    #[test]
    fn the_table_fills_and_raw_words_that_are_not_handles_are_null() {
        let mut ledger = Ledger::new();
        let mut handles = Vec::new();
        for i in 0..MAX_SLOTS {
            handles.push(
                ledger
                    .mint(gate(i as u32), Rights::new(SEND).unwrap())
                    .unwrap(),
            );
        }
        assert_eq!(ledger.mint(gate(99), Rights::EMPTY), Err(Error::Exhausted));
        assert!(Handle::from_raw(0).is_null());
        assert!(Handle::from_raw(u64::MAX).is_null());
        assert_eq!(Handle::from_raw(handles[0].raw()), handles[0]);
    }

    #[test]
    fn unknown_right_bits_are_rejected() {
        assert!(Rights::new(1 << 31).is_none());
        assert!(Rights::new(SEND | (1 << 20)).is_none());
    }

    #[test]
    fn socket_handles_are_task_local_and_never_grantable() {
        let socket = ObjectId {
            kind: ObjectKind::Socket,
            id: 7,
        };
        let rights = Rights::new(READ | WRITE).unwrap();
        let mut first = Ledger::new();
        let second = Ledger::new();
        let handle = first.mint(socket, rights).unwrap();
        assert!(first.lookup(handle, rights).is_ok());
        assert_eq!(second.lookup(handle, Rights::EMPTY), Err(Error::BadHandle));
        assert_eq!(
            first.duplicate(handle, Rights::new(GRANT).unwrap()),
            Err(Error::NotSubset)
        );
        assert_eq!(
            first.take(handle, Rights::new(GRANT).unwrap()),
            Err(Error::Denied)
        );
        assert_eq!(first.close(handle).unwrap(), socket);
        assert!(second.lookup(handle, Rights::EMPTY).is_err());
    }

    /// Random sequences of mint, duplicate, lookup, take and close never panic, and a
    /// closed or reduced handle never gains a right.
    #[test]
    fn fuzz_operations_keep_the_invariants() {
        let mut rng = 0x4e_d6_51_u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut ledger = Ledger::new();
        let mut live: Vec<(Handle, u32)> = Vec::new();
        for _ in 0..5_000 {
            match next() % 5 {
                0 => {
                    let bits = (next() as u32) & Rights::ALL.bits();
                    let rights = Rights::new(bits).unwrap();
                    if let Ok(h) = ledger.mint(gate((next() % 100) as u32), rights) {
                        live.push((h, bits));
                    }
                }
                1 if !live.is_empty() => {
                    let i = (next() as usize) % live.len();
                    let (h, bits) = live[i];
                    let ask = (next() as u32) & Rights::ALL.bits();
                    match ledger.duplicate(h, Rights::new(ask).unwrap()) {
                        Ok(child) => {
                            assert_eq!(ask & !bits, 0, "duplicate gained a right");
                            live.push((child, ask));
                        }
                        Err(Error::NotSubset) => assert_ne!(ask & !bits, 0),
                        Err(Error::Exhausted) => {}
                        Err(other) => panic!("unexpected {other:?}"),
                    }
                }
                2 if !live.is_empty() => {
                    let i = (next() as usize) % live.len();
                    let (h, bits) = live[i];
                    let need = (next() as u32) & Rights::ALL.bits();
                    match ledger.lookup(h, Rights::new(need).unwrap()) {
                        Ok(_) => assert_eq!(need & !bits, 0),
                        Err(Error::Denied) => assert_ne!(need & !bits, 0),
                        Err(other) => panic!("unexpected {other:?}"),
                    }
                }
                3 if !live.is_empty() => {
                    let i = (next() as usize) % live.len();
                    let (h, _) = live.swap_remove(i);
                    ledger.close(h).unwrap();
                    assert_eq!(ledger.lookup(h, Rights::EMPTY), Err(Error::BadHandle));
                }
                _ => {
                    assert_eq!(
                        ledger.lookup(Handle::from_raw(next()), Rights::EMPTY),
                        Err(Error::BadHandle)
                    );
                }
            }
            assert!(ledger.live() <= MAX_SLOTS);
        }
    }
}
