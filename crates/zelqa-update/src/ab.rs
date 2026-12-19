// SPDX-License-Identifier: Apache-2.0
//! A/B slot metadata stored in two CRC-protected 512-byte sectors (M15 T2).
//!
//! Sector 0 and sector 1 each hold a complete copy of the same metadata.
//! Every commit increments the generation and writes both copies; a reader
//! validates both and chooses the valid copy with the highest generation.
//! A torn write or a failed second write therefore leaves the previous valid
//! copy behind, never an unreadable state.
//!
//! Layout of one 512-byte metadata sector:
//! - 0..8: magic `ZELQAAB1`
//! - 8..12: format version (1)
//! - 12..16: flags (must be 0)
//! - 16..24: generation (nonzero, increasing)
//! - 24: active slot (`0` = A, `1` = B)
//! - 25: recovery flag (`0` or `1`)
//! - 26..64: reserved (must be 0)
//! - 64..224: slot A record (160 bytes)
//! - 224..384: slot B record (160 bytes)
//! - 384..508: reserved (must be 0)
//! - 508..512: CRC-32 of bytes 0..508
//!
//! Slot record (160 bytes):
//! - 0..32: SHA-256 of the slot's ZELSYS1 image
//! - 32..40: build id (nonzero for non-empty slots)
//! - 40..48: image length in bytes (nonzero for non-empty slots)
//! - 48..54: version major, minor, patch (three little-endian u16)
//! - 54..56: reserved (must be 0)
//! - 56: state (`0` empty, `1` good, `2` pending, `3` bad)
//! - 57: remaining boot tries (0..=3 for pending, 0 otherwise)
//! - 58..160: reserved (must be 0)

use super::{Version, crc32};
use alloc::string::String;

/// Size of one metadata sector in bytes.
pub const META_SECTOR_SIZE: usize = 512;
/// Number of copies of the metadata.
pub const META_COPIES: usize = 2;
/// Logical block addresses of the two copies.
pub const META_LBAS: [u64; META_COPIES] = [0, 1];
/// Maximum automatic boot attempts for a pending slot.
pub const MAX_BOOT_TRIES: u8 = 3;
/// Fixed metadata magic.
pub const AB_MAGIC: &[u8; 8] = b"ZELQAAB1";
/// Metadata format version.
pub const AB_VERSION: u32 = 1;

const HEADER_LEN: usize = 64;
const SLOT_RECORD_LEN: usize = 160;
const CRC_OFFSET: usize = 508;

/// One of the two system slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    /// Numeric index used in the metadata byte.
    pub fn index(self) -> u8 {
        match self {
            Slot::A => 0,
            Slot::B => 1,
        }
    }

    /// The other slot.
    pub fn other(self) -> Self {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }

    fn from_index(index: u8) -> Result<Self, AbError> {
        match index {
            0 => Ok(Slot::A),
            1 => Ok(Slot::B),
            _ => Err(AbError::BadActive),
        }
    }
}

/// Lifecycle state of one system slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    Empty,
    Good,
    Pending,
    Bad,
}

impl SlotState {
    fn to_byte(self) -> u8 {
        match self {
            SlotState::Empty => 0,
            SlotState::Good => 1,
            SlotState::Pending => 2,
            SlotState::Bad => 3,
        }
    }

    fn from_byte(byte: u8) -> Result<Self, AbError> {
        match byte {
            0 => Ok(SlotState::Empty),
            1 => Ok(SlotState::Good),
            2 => Ok(SlotState::Pending),
            3 => Ok(SlotState::Bad),
            _ => Err(AbError::BadSlotState),
        }
    }
}

/// The version and digest information for one A/B slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotInfo {
    state: SlotState,
    version: Version,
    build_id: u64,
    image_len: u64,
    image_sha256: [u8; 32],
    tries_left: u8,
}

impl SlotInfo {
    /// An unused slot with zeroed fields.
    pub const fn empty() -> Self {
        Self {
            state: SlotState::Empty,
            version: Version {
                major: 0,
                minor: 0,
                patch: 0,
            },
            build_id: 0,
            image_len: 0,
            image_sha256: [0u8; 32],
            tries_left: 0,
        }
    }

    /// A slot holding a known-good image.
    pub fn good(version: Version, build_id: u64, image_len: u64, image_sha256: [u8; 32]) -> Self {
        Self {
            state: SlotState::Good,
            version,
            build_id,
            image_len,
            image_sha256,
            tries_left: 0,
        }
    }

    /// A candidate image waiting for its first successful boot confirmation.
    /// `tries_left` is 0..=3; the last stored value 0 means the next failed
    /// boot attempt falls back without trying this slot again.
    pub fn pending(
        version: Version,
        build_id: u64,
        image_len: u64,
        image_sha256: [u8; 32],
        tries_left: u8,
    ) -> Self {
        Self {
            state: SlotState::Pending,
            version,
            build_id,
            image_len,
            image_sha256,
            tries_left,
        }
    }

    pub fn state(&self) -> SlotState {
        self.state
    }

    pub fn version(&self) -> Version {
        self.version
    }

    pub fn build_id(&self) -> u64 {
        self.build_id
    }

    pub fn image_len(&self) -> u64 {
        self.image_len
    }

    pub fn image_sha256(&self) -> [u8; 32] {
        self.image_sha256
    }

    pub fn tries_left(&self) -> u8 {
        self.tries_left
    }

    /// Returns a copy with a new state and try counter. Callers pass the
    /// result to [`AbMetadata::set_slot`], which validates the combination.
    pub fn changed_state(self, state: SlotState, tries_left: u8) -> Self {
        Self {
            state,
            tries_left,
            ..self
        }
    }

    fn check_invariants(&self, slot: Slot) -> Result<(), AbError> {
        match self.state {
            SlotState::Empty => {
                if self.build_id != 0
                    || self.image_len != 0
                    || self.image_sha256 != [0u8; 32]
                    || self.version
                        != (Version {
                            major: 0,
                            minor: 0,
                            patch: 0,
                        })
                    || self.tries_left != 0
                {
                    return Err(AbError::BadSlotFields(slot));
                }
            }
            SlotState::Good | SlotState::Bad => {
                if self.build_id == 0 || self.image_len == 0 {
                    return Err(AbError::BadSlotFields(slot));
                }
                if self.tries_left != 0 {
                    return Err(AbError::BadTries(slot));
                }
            }
            SlotState::Pending => {
                if self.build_id == 0 || self.image_len == 0 {
                    return Err(AbError::BadSlotFields(slot));
                }
                if self.tries_left > MAX_BOOT_TRIES {
                    return Err(AbError::BadTries(slot));
                }
            }
        }
        Ok(())
    }
}

/// Complete A/B metadata state as stored in one sector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbMetadata {
    generation: u64,
    active: Slot,
    recovery: bool,
    slots: [SlotInfo; 2],
}

impl AbMetadata {
    fn blank() -> Self {
        Self {
            generation: 0,
            active: Slot::A,
            recovery: false,
            slots: [SlotInfo::empty(), SlotInfo::empty()],
        }
    }

    /// Fresh metadata after installing the first good image into slot A.
    pub fn installed(
        version: Version,
        build_id: u64,
        image_len: u64,
        image_sha256: [u8; 32],
    ) -> Self {
        let mut meta = Self::blank();
        meta.slots[0] = SlotInfo::good(version, build_id, image_len, image_sha256);
        meta
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn active(&self) -> Slot {
        self.active
    }

    pub fn recovery(&self) -> bool {
        self.recovery
    }

    pub fn slot(&self, slot: Slot) -> SlotInfo {
        self.slots[slot.index() as usize]
    }

    /// Sets the active slot (A or B).
    pub fn set_active(&mut self, slot: Slot) {
        self.active = slot;
    }

    /// Sets or clears the explicit recovery flag.
    pub fn set_recovery(&mut self, recovery: bool) {
        self.recovery = recovery;
    }

    /// Replaces the record for one slot after checking its invariants.
    pub fn set_slot(&mut self, slot: Slot, info: SlotInfo) -> Result<(), AbError> {
        info.check_invariants(slot)?;
        self.slots[slot.index() as usize] = info;
        Ok(())
    }

    /// Validates all invariants and encodes the 512-byte sector.
    pub fn encode(&self) -> Result<[u8; META_SECTOR_SIZE], AbError> {
        if self.generation == 0 {
            return Err(AbError::BadGeneration);
        }
        self.slots[0].check_invariants(Slot::A)?;
        self.slots[1].check_invariants(Slot::B)?;
        let mut out = [0u8; META_SECTOR_SIZE];
        out[..8].copy_from_slice(AB_MAGIC);
        out[8..12].copy_from_slice(&AB_VERSION.to_le_bytes());
        out[16..24].copy_from_slice(&self.generation.to_le_bytes());
        out[24] = self.active.index();
        out[25] = u8::from(self.recovery);
        for (index, info) in self.slots.iter().enumerate() {
            let base = HEADER_LEN + index * SLOT_RECORD_LEN;
            out[base..base + 32].copy_from_slice(&info.image_sha256);
            out[base + 32..base + 40].copy_from_slice(&info.build_id.to_le_bytes());
            out[base + 40..base + 48].copy_from_slice(&info.image_len.to_le_bytes());
            out[base + 48..base + 50].copy_from_slice(&info.version.major.to_le_bytes());
            out[base + 50..base + 52].copy_from_slice(&info.version.minor.to_le_bytes());
            out[base + 52..base + 54].copy_from_slice(&info.version.patch.to_le_bytes());
            out[base + 56] = info.state.to_byte();
            out[base + 57] = info.tries_left;
        }
        let crc = crc32(&out[..CRC_OFFSET]);
        out[CRC_OFFSET..].copy_from_slice(&crc.to_le_bytes());
        Ok(out)
    }

    /// Decodes and validates one 512-byte metadata sector.
    pub fn decode(blob: &[u8; META_SECTOR_SIZE]) -> Result<Self, AbError> {
        if &blob[..8] != AB_MAGIC {
            return Err(AbError::BadMagic);
        }
        if u32::from_le_bytes([blob[8], blob[9], blob[10], blob[11]]) != AB_VERSION {
            return Err(AbError::BadVersion);
        }
        if u32::from_le_bytes([blob[12], blob[13], blob[14], blob[15]]) != 0 {
            return Err(AbError::BadFlags);
        }
        if blob[26..HEADER_LEN].iter().any(|&b| b != 0)
            || blob[384..CRC_OFFSET].iter().any(|&b| b != 0)
        {
            return Err(AbError::BadReserved);
        }
        let stored_crc = u32::from_le_bytes([
            blob[CRC_OFFSET],
            blob[CRC_OFFSET + 1],
            blob[CRC_OFFSET + 2],
            blob[CRC_OFFSET + 3],
        ]);
        if crc32(&blob[..CRC_OFFSET]) != stored_crc {
            return Err(AbError::BadCrc);
        }
        let generation = u64::from_le_bytes(
            blob[16..24]
                .try_into()
                .map_err(|_| AbError::BadGeneration)?,
        );
        if generation == 0 {
            return Err(AbError::BadGeneration);
        }
        let active = Slot::from_index(blob[24])?;
        let recovery = match blob[25] {
            0 => false,
            1 => true,
            _ => return Err(AbError::BadRecovery),
        };
        let mut slots = [SlotInfo::empty(), SlotInfo::empty()];
        for (index, slot) in [Slot::A, Slot::B].into_iter().enumerate() {
            let base = HEADER_LEN + index * SLOT_RECORD_LEN;
            let record = &blob[base..base + SLOT_RECORD_LEN];
            if record[54..56].iter().any(|&b| b != 0) || record[58..].iter().any(|&b| b != 0) {
                return Err(AbError::BadReserved);
            }
            let mut sha = [0u8; 32];
            sha.copy_from_slice(&record[0..32]);
            let mut build_raw = [0u8; 8];
            build_raw.copy_from_slice(&record[32..40]);
            let build_id = u64::from_le_bytes(build_raw);
            let mut len_raw = [0u8; 8];
            len_raw.copy_from_slice(&record[40..48]);
            let image_len = u64::from_le_bytes(len_raw);
            let version = Version {
                major: u16::from_le_bytes([record[48], record[49]]),
                minor: u16::from_le_bytes([record[50], record[51]]),
                patch: u16::from_le_bytes([record[52], record[53]]),
            };
            let state = SlotState::from_byte(record[56])?;
            let tries_left = record[57];
            let info = SlotInfo {
                state,
                version,
                build_id,
                image_len,
                image_sha256: sha,
                tries_left,
            };
            info.check_invariants(slot)?;
            slots[index] = info;
        }
        Ok(Self {
            generation,
            active,
            recovery,
            slots,
        })
    }
}

/// Why an A/B metadata operation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbError {
    Io,
    BadMagic,
    BadVersion,
    BadFlags,
    BadReserved,
    BadCrc,
    BadGeneration,
    BadActive,
    BadRecovery,
    BadSlotState,
    BadSlotFields(Slot),
    BadTries(Slot),
    NoValidCopy,
    ConflictingCopies,
    GenerationOverflow,
    SlotNotInactive,
    SlotNotGood,
    SlotNotPending,
    SlotPending,
    NoFallback,
    RecoveryNotSet,
    RecoveryActive,
    SlotNotActive,
}

impl AbError {
    /// A short stable text for logs and test failures.
    pub fn message(self) -> &'static str {
        match self {
            AbError::Io => "metadata device I/O failed",
            AbError::BadMagic => "A/B metadata magic is not ZELQAAB1",
            AbError::BadVersion => "unsupported A/B metadata version",
            AbError::BadFlags => "A/B metadata flags are not zero",
            AbError::BadReserved => "reserved A/B metadata bytes are not zero",
            AbError::BadCrc => "A/B metadata CRC-32 does not match",
            AbError::BadGeneration => "A/B metadata generation is zero",
            AbError::BadActive => "active slot is not A or B",
            AbError::BadRecovery => "recovery flag is not 0 or 1",
            AbError::BadSlotState => "slot state byte is unknown",
            AbError::BadSlotFields(_) => "slot fields do not match its state",
            AbError::BadTries(_) => "slot try counter is out of range",
            AbError::NoValidCopy => "both A/B metadata copies are invalid",
            AbError::ConflictingCopies => "both copies have the same generation but differ",
            AbError::GenerationOverflow => "A/B metadata generation overflowed",
            AbError::SlotNotInactive => "target slot is not the inactive slot",
            AbError::SlotNotGood => "slot is not Good",
            AbError::SlotNotPending => "slot is not Pending",
            AbError::SlotPending => "the other slot is still Pending",
            AbError::NoFallback => "no Good fallback slot exists",
            AbError::RecoveryNotSet => "recovery mode is not set",
            AbError::RecoveryActive => "recovery mode is active",
            AbError::SlotNotActive => "slot is not the active slot",
        }
    }
}

/// Minimal two-sector device used by the metadata store.
pub trait MetaDevice {
    /// Reads one 512-byte sector.
    fn read_sector(&mut self, lba: u64, out: &mut [u8; META_SECTOR_SIZE]) -> Result<(), AbError>;
    /// Writes one 512-byte sector.
    fn write_sector(&mut self, lba: u64, data: &[u8; META_SECTOR_SIZE]) -> Result<(), AbError>;
}

/// Loads the newest valid metadata copy. Both copies must be invalid to fail.
pub fn load<D: MetaDevice + ?Sized>(dev: &mut D) -> Result<AbMetadata, AbError> {
    let mut valid: [Option<AbMetadata>; META_COPIES] = [None, None];
    for i in 0..META_COPIES {
        let mut buf = [0u8; META_SECTOR_SIZE];
        if dev.read_sector(META_LBAS[i], &mut buf).is_err() {
            continue;
        }
        if let Ok(meta) = AbMetadata::decode(&buf) {
            valid[i] = Some(meta);
        }
    }
    match (valid[0].take(), valid[1].take()) {
        (Some(a), Some(b)) => {
            if a.generation > b.generation {
                Ok(a)
            } else if b.generation > a.generation {
                Ok(b)
            } else if a == b {
                Ok(a)
            } else {
                Err(AbError::ConflictingCopies)
            }
        }
        (Some(a), None) => Ok(a),
        (None, Some(b)) => Ok(b),
        (None, None) => Err(AbError::NoValidCopy),
    }
}

/// Atomically advances metadata to the next generation and writes both copies.
/// The in-memory `meta` is updated before the writes; if a write fails the
/// reader still falls back to whichever valid copy survived.
pub fn commit<D: MetaDevice + ?Sized>(dev: &mut D, meta: &mut AbMetadata) -> Result<(), AbError> {
    let next = meta
        .generation
        .checked_add(1)
        .ok_or(AbError::GenerationOverflow)?;
    let mut candidate = meta.clone();
    candidate.generation = next;
    let blob = candidate.encode()?;
    *meta = candidate;
    dev.write_sector(META_LBAS[0], &blob)?;
    dev.write_sector(META_LBAS[1], &blob)?;
    Ok(())
}

/// Formats a fresh device with installed slot A Good and slot B Empty.
pub fn format<D: MetaDevice + ?Sized>(
    dev: &mut D,
    version: Version,
    build_id: u64,
    image_len: u64,
    image_sha256: [u8; 32],
) -> Result<AbMetadata, AbError> {
    let mut meta = AbMetadata::installed(version, build_id, image_len, image_sha256);
    commit(dev, &mut meta)?;
    Ok(meta)
}

/// Formats a readable one-line summary for logs and recovery UI.
pub fn summary(meta: &AbMetadata) -> String {
    let fmt = |slot: Slot| {
        let info = meta.slot(slot);
        let mut text = String::new();
        text.push_str(match slot {
            Slot::A => "A",
            Slot::B => "B",
        });
        text.push('=');
        text.push_str(match info.state() {
            SlotState::Empty => "empty",
            SlotState::Good => "good",
            SlotState::Pending => "pending",
            SlotState::Bad => "bad",
        });
        if info.state() != SlotState::Empty {
            text.push('(');
            text.push_str(&info.version().to_text());
            text.push(')');
        }
        text
    };
    let mut out = fmt(Slot::A);
    out.push(' ');
    out.push_str(&fmt(Slot::B));
    out.push_str(if meta.recovery() {
        " recovery"
    } else {
        " active="
    });
    if !meta.recovery() {
        out.push_str(match meta.active() {
            Slot::A => "A",
            Slot::B => "B",
        });
    }
    out
}

/// What the boot chooser decided for this start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootDecision {
    /// Boot this slot. `pending` is true while the slot still needs confirmation.
    Boot {
        slot: Slot,
        pending: bool,
        changed: bool,
    },
    /// Both slots are unusable or recovery was requested explicitly.
    Recovery { changed: bool },
}

impl BootDecision {
    /// True when `on_boot` changed metadata and the caller should commit it.
    pub fn changed(self) -> bool {
        match self {
            BootDecision::Boot { changed, .. } | BootDecision::Recovery { changed } => changed,
        }
    }

    /// True when the decision is recovery mode.
    pub fn is_recovery(self) -> bool {
        matches!(self, BootDecision::Recovery { .. })
    }
}

/// Starts an update into the inactive slot. The current active slot must be
/// Good and recovery must not be active. The new slot becomes Pending with
/// `MAX_BOOT_TRIES`, and `active` points at it so the next boot tries it.
/// The caller commits the updated metadata.
pub fn begin_update(
    meta: &mut AbMetadata,
    version: Version,
    build_id: u64,
    image_len: u64,
    image_sha256: [u8; 32],
) -> Result<Slot, AbError> {
    if meta.recovery() {
        return Err(AbError::RecoveryActive);
    }
    let current = meta.active();
    if meta.slot(current).state() != SlotState::Good {
        return Err(AbError::SlotNotGood);
    }
    let target = current.other();
    if meta.slot(target).state() == SlotState::Pending {
        return Err(AbError::SlotPending);
    }
    let pending = SlotInfo::pending(version, build_id, image_len, image_sha256, MAX_BOOT_TRIES);
    meta.set_slot(target, pending)?;
    meta.set_active(target);
    Ok(target)
}

fn fallback<F>(meta: &mut AbMetadata, image_ok: &mut F) -> Result<BootDecision, AbError>
where
    F: FnMut(Slot, &SlotInfo) -> bool,
{
    let other = meta.active().other();
    let info = meta.slot(other);
    if info.state() == SlotState::Good {
        if image_ok(other, &info) {
            meta.set_active(other);
            return Ok(BootDecision::Boot {
                slot: other,
                pending: false,
                changed: true,
            });
        }
        meta.set_slot(other, info.changed_state(SlotState::Bad, 0))?;
    }
    meta.set_recovery(true);
    Ok(BootDecision::Recovery { changed: true })
}

/// Chooses the slot to boot from the current metadata, changing state as
/// needed: a Pending slot is verified and uses one try; a damaged slot is
/// marked Bad; a failed or exhausted pending slot falls back to the other
/// Good slot automatically; if no Good slot remains, recovery is set.
/// The caller commits the metadata when [`BootDecision::changed`] is true.
pub fn on_boot<F>(meta: &mut AbMetadata, mut image_ok: F) -> Result<BootDecision, AbError>
where
    F: FnMut(Slot, &SlotInfo) -> bool,
{
    if meta.recovery() {
        return Ok(BootDecision::Recovery { changed: false });
    }
    let active = meta.active();
    let info = meta.slot(active);
    match info.state() {
        SlotState::Good => {
            if image_ok(active, &info) {
                Ok(BootDecision::Boot {
                    slot: active,
                    pending: false,
                    changed: false,
                })
            } else {
                meta.set_slot(active, info.changed_state(SlotState::Bad, 0))?;
                fallback(meta, &mut image_ok)
            }
        }
        SlotState::Pending => {
            if !image_ok(active, &info) {
                meta.set_slot(active, info.changed_state(SlotState::Bad, 0))?;
                return fallback(meta, &mut image_ok);
            }
            if info.tries_left() == 0 {
                meta.set_slot(active, info.changed_state(SlotState::Bad, 0))?;
                return fallback(meta, &mut image_ok);
            }
            let next = info.changed_state(SlotState::Pending, info.tries_left() - 1);
            meta.set_slot(active, next)?;
            Ok(BootDecision::Boot {
                slot: active,
                pending: true,
                changed: true,
            })
        }
        SlotState::Empty | SlotState::Bad => fallback(meta, &mut image_ok),
    }
}

/// Confirms that the active Pending slot reached userland successfully.
/// A slot that is already Good stays confirmed (idempotent).
pub fn confirm(meta: &mut AbMetadata, slot: Slot) -> Result<(), AbError> {
    if meta.recovery() {
        return Err(AbError::RecoveryActive);
    }
    if meta.active() != slot {
        return Err(AbError::SlotNotActive);
    }
    let info = meta.slot(slot);
    match info.state() {
        SlotState::Pending => meta.set_slot(slot, info.changed_state(SlotState::Good, 0)),
        SlotState::Good => Ok(()),
        _ => Err(AbError::SlotNotPending),
    }
}
