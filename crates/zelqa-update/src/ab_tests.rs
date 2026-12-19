// SPDX-License-Identifier: Apache-2.0
//! Host tests, torn-write simulation and fuzzing for A/B metadata (M15 T2).

use super::ab::*;
use super::{Version, crc32};
use alloc::vec;
use alloc::vec::Vec;

struct MemDev {
    sectors: [[u8; META_SECTOR_SIZE]; META_COPIES],
    writes: usize,
    fail_writes: Vec<usize>,
    torn_writes: Vec<usize>,
    fail_reads: Vec<u64>,
}

impl MemDev {
    fn new() -> Self {
        Self {
            sectors: [[0u8; META_SECTOR_SIZE]; META_COPIES],
            writes: 0,
            fail_writes: Vec::new(),
            torn_writes: Vec::new(),
            fail_reads: Vec::new(),
        }
    }
}

impl MetaDevice for MemDev {
    fn read_sector(&mut self, lba: u64, out: &mut [u8; META_SECTOR_SIZE]) -> Result<(), AbError> {
        if self.fail_reads.contains(&lba) {
            return Err(AbError::Io);
        }
        let idx = usize::try_from(lba).map_err(|_| AbError::Io)?;
        let sector = self.sectors.get(idx).ok_or(AbError::Io)?;
        *out = *sector;
        Ok(())
    }

    fn write_sector(&mut self, lba: u64, data: &[u8; META_SECTOR_SIZE]) -> Result<(), AbError> {
        let op = self.writes;
        self.writes += 1;
        if self.fail_writes.contains(&op) {
            return Err(AbError::Io);
        }
        let idx = usize::try_from(lba).map_err(|_| AbError::Io)?;
        let sector = self.sectors.get_mut(idx).ok_or(AbError::Io)?;
        if self.torn_writes.contains(&op) {
            sector[..META_SECTOR_SIZE / 2].copy_from_slice(&data[..META_SECTOR_SIZE / 2]);
        } else {
            *sector = *data;
        }
        Ok(())
    }
}

fn v(major: u16, minor: u16, patch: u16) -> Version {
    Version {
        major,
        minor,
        patch,
    }
}

fn sha(byte: u8) -> [u8; 32] {
    [byte; 32]
}

fn fix_crc(blob: &mut [u8; META_SECTOR_SIZE]) {
    let crc = crc32(&blob[..508]);
    blob[508..].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn format_commit_load_roundtrip() {
    let mut dev = MemDev::new();
    let meta = format(&mut dev, v(1, 2, 3), 42, 1000, sha(7)).unwrap();
    assert_eq!(meta.generation(), 1);
    assert_eq!(meta.active(), Slot::A);
    assert!(!meta.recovery());
    assert_eq!(meta.slot(Slot::A).state(), SlotState::Good);
    assert_eq!(meta.slot(Slot::A).version(), v(1, 2, 3));
    assert_eq!(meta.slot(Slot::A).build_id(), 42);
    assert_eq!(meta.slot(Slot::A).image_len(), 1000);
    assert_eq!(meta.slot(Slot::A).image_sha256(), sha(7));
    assert_eq!(meta.slot(Slot::B), SlotInfo::empty());
    assert_eq!(dev.writes, 2);
    let loaded = load(&mut dev).unwrap();
    assert_eq!(loaded, meta);
    assert_eq!(summary(&loaded), "A=good(1.2.3) B=empty active=A");

    let mut next = loaded.clone();
    next.set_active(Slot::B);
    next.set_recovery(true);
    commit(&mut dev, &mut next).unwrap();
    assert_eq!(next.generation(), 2);
    let loaded = load(&mut dev).unwrap();
    assert_eq!(loaded.generation(), 2);
    assert_eq!(loaded.active(), Slot::B);
    assert!(loaded.recovery());
    assert!(summary(&loaded).contains("recovery"));
}

#[test]
fn torn_or_failed_writes_keep_a_valid_copy() {
    let base_version = v(1, 0, 0);
    for torn_op in 0..2 {
        let mut dev = MemDev::new();
        let meta = format(&mut dev, base_version, 1, 100, sha(1)).unwrap();
        dev.torn_writes.push(2 + torn_op); // first commit writes ops 2 and 3
        let mut next = meta.clone();
        next.set_active(Slot::B);
        let result = commit(&mut dev, &mut next);
        assert!(result.is_ok());
        let loaded = load(&mut dev).unwrap();
        assert_eq!(loaded.generation(), 2);
        assert_eq!(loaded.active(), Slot::B);
    }

    for failed_op in 0..2 {
        let mut dev = MemDev::new();
        let meta = format(&mut dev, base_version, 1, 100, sha(1)).unwrap();
        dev.fail_writes.push(2 + failed_op);
        let mut next = meta.clone();
        next.set_active(Slot::B);
        assert_eq!(commit(&mut dev, &mut next), Err(AbError::Io));
        let loaded = load(&mut dev).unwrap();
        if failed_op == 0 {
            // Neither copy was written: the old state is still the only one.
            assert_eq!(loaded.generation(), 1);
            assert_eq!(loaded.active(), Slot::A);
        } else {
            // Copy 0 is already the new state, so the reader sees it.
            assert_eq!(loaded.generation(), 2);
            assert_eq!(loaded.active(), Slot::B);
        }
    }

    let mut dev = MemDev::new();
    let meta = format(&mut dev, base_version, 1, 100, sha(1)).unwrap();
    dev.fail_reads.push(0);
    assert_eq!(load(&mut dev).unwrap(), meta);
    dev.fail_reads = vec![0];
    dev.sectors[0][0] ^= 1;
    assert_eq!(load(&mut dev).unwrap(), meta);
    dev.sectors[1][0] ^= 1;
    assert_eq!(load(&mut dev), Err(AbError::NoValidCopy));
}

#[test]
fn conflicting_same_generation_copies_are_rejected() {
    let mut dev_a = MemDev::new();
    let meta_a = format(&mut dev_a, v(1, 0, 0), 1, 10, sha(1)).unwrap();
    let mut blob_a = meta_a.encode().unwrap();
    let mut dev_b = MemDev::new();
    let meta_b = format(&mut dev_b, v(1, 0, 0), 1, 10, sha(1)).unwrap();
    let mut blob_b = meta_b.encode().unwrap();
    blob_b[24] = Slot::B.index(); // same generation, different active slot
    fix_crc(&mut blob_b);
    let mut dev = MemDev::new();
    dev.sectors[0] = blob_a;
    dev.sectors[1] = blob_b;
    assert_eq!(load(&mut dev), Err(AbError::ConflictingCopies));
    fix_crc(&mut blob_a);
    let mut dev = MemDev::new();
    dev.sectors[0] = blob_a;
    dev.sectors[1] = blob_a;
    assert_eq!(load(&mut dev).unwrap(), meta_a);
}

#[test]
fn slot_invariants_are_enforced() {
    let mut meta = AbMetadata::installed(v(1, 0, 0), 1, 10, sha(1));
    assert_eq!(meta.slot(Slot::B), SlotInfo::empty());
    let zero_good = SlotInfo::good(v(1, 0, 0), 0, 10, sha(1));
    assert_eq!(
        meta.set_slot(Slot::B, zero_good),
        Err(AbError::BadSlotFields(Slot::B))
    );
    let zero_len = SlotInfo::good(v(1, 0, 0), 1, 0, sha(1));
    assert_eq!(
        meta.set_slot(Slot::B, zero_len),
        Err(AbError::BadSlotFields(Slot::B))
    );
    let pending = pending_info().changed_state(SlotState::Pending, MAX_BOOT_TRIES + 1);
    assert_eq!(
        meta.set_slot(Slot::B, pending),
        Err(AbError::BadTries(Slot::B))
    );
    assert_eq!(meta.encode().unwrap_err(), AbError::BadGeneration);
    let mut dev = MemDev::new();
    assert_eq!(
        format(&mut dev, v(1, 0, 0), 0, 10, sha(1)).unwrap_err(),
        AbError::BadSlotFields(Slot::A)
    );
    assert_eq!(
        format(&mut dev, v(1, 0, 0), 1, 0, sha(1)).unwrap_err(),
        AbError::BadSlotFields(Slot::A)
    );
}

fn pending_info() -> SlotInfo {
    let mut dev = MemDev::new();
    let meta = format(&mut dev, v(1, 0, 0), 1, 10, sha(1)).unwrap();
    let good = meta.slot(Slot::A);
    good.changed_state(SlotState::Pending, 2)
}

#[test]
fn decode_rejects_corrupted_fields_and_crc() {
    let mut dev = MemDev::new();
    let meta = format(&mut dev, v(2, 3, 4), 9, 500, sha(5)).unwrap();
    let original = meta.encode().unwrap();
    assert_eq!(AbMetadata::decode(&original).unwrap(), meta);

    let cases: &[(usize, u8, AbError)] = &[
        (0, 1, AbError::BadMagic),
        (8, 2, AbError::BadVersion),
        (12, 1, AbError::BadFlags),
        (24, 2, AbError::BadActive),
        (25, 2, AbError::BadRecovery),
        (26, 1, AbError::BadReserved),
        (64 + 54, 1, AbError::BadReserved),
        (64 + 56, 4, AbError::BadSlotState),
        (64 + 57, 1, AbError::BadTries(Slot::A)),
        (224 + 56, 1, AbError::BadSlotFields(Slot::B)),
        (384, 1, AbError::BadReserved),
        (508, 1, AbError::BadCrc),
    ];
    for &(at, xor, expected) in cases {
        let mut blob = original;
        blob[at] ^= xor;
        if at != 508 {
            fix_crc(&mut blob);
        }
        assert_eq!(
            AbMetadata::decode(&blob).unwrap_err(),
            expected,
            "byte {at}"
        );
    }

    let mut blob = original;
    blob[16..24].copy_from_slice(&0u64.to_le_bytes());
    fix_crc(&mut blob);
    assert_eq!(
        AbMetadata::decode(&blob).unwrap_err(),
        AbError::BadGeneration
    );

    let mut blob = original;
    blob[64 + 32..64 + 40].copy_from_slice(&0u64.to_le_bytes());
    fix_crc(&mut blob);
    assert_eq!(
        AbMetadata::decode(&blob).unwrap_err(),
        AbError::BadSlotFields(Slot::A)
    );

    let mut blob = original;
    blob[64 + 40..64 + 48].copy_from_slice(&0u64.to_le_bytes());
    fix_crc(&mut blob);
    assert_eq!(
        AbMetadata::decode(&blob).unwrap_err(),
        AbError::BadSlotFields(Slot::A)
    );

    let mut blob = original;
    blob[224] = 1;
    fix_crc(&mut blob);
    assert_eq!(
        AbMetadata::decode(&blob).unwrap_err(),
        AbError::BadSlotFields(Slot::B)
    );
}

#[test]
fn generation_overflow_does_not_write() {
    let mut dev = MemDev::new();
    let meta = format(&mut dev, v(1, 0, 0), 1, 10, sha(1)).unwrap();
    let mut blob = meta.encode().unwrap();
    blob[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
    fix_crc(&mut blob);
    let mut dev = MemDev::new();
    dev.sectors[0] = blob;
    dev.sectors[1] = blob;
    let mut loaded = load(&mut dev).unwrap();
    assert_eq!(loaded.generation(), u64::MAX);
    let before = dev.writes;
    assert_eq!(
        commit(&mut dev, &mut loaded),
        Err(AbError::GenerationOverflow)
    );
    assert_eq!(dev.writes, before);
}

#[test]
fn fuzz_decode_and_mutations_never_panic() {
    let mut dev = MemDev::new();
    let meta = format(&mut dev, v(1, 0, 0), 1, 10, sha(1)).unwrap();
    let base = meta.encode().unwrap();
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let mut accepted = 0usize;
    for round in 0..3000 {
        let mut blob = base;
        match round % 3 {
            0 => {
                let idx = (next() as usize) % META_SECTOR_SIZE;
                blob[idx] ^= 1 << (next() % 8);
            }
            1 => {
                for _ in 0..((next() as usize) % 8 + 1) {
                    let idx = (next() as usize) % META_SECTOR_SIZE;
                    blob[idx] = next() as u8;
                }
            }
            _ => {
                for b in &mut blob {
                    *b = next() as u8;
                }
                blob[..8].copy_from_slice(AB_MAGIC);
            }
        }
        if AbMetadata::decode(&blob).is_ok() {
            accepted += 1;
        }
    }
    assert_eq!(accepted, 0, "mutated metadata was accepted");
    for _ in 0..3000 {
        let mut blob = [0u8; META_SECTOR_SIZE];
        for b in &mut blob {
            *b = next() as u8;
        }
        assert!(AbMetadata::decode(&blob).is_err());
    }
}

fn ok_all(_slot: Slot, _info: &SlotInfo) -> bool {
    true
}

#[test]
fn begin_update_switches_to_pending_inactive_slot_and_commit_persists() {
    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    let target = begin_update(&mut meta, v(2, 0, 0), 2, 200, sha(2)).unwrap();
    assert_eq!(target, Slot::B);
    assert_eq!(meta.active(), Slot::B);
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Pending);
    assert_eq!(meta.slot(Slot::B).tries_left(), MAX_BOOT_TRIES);
    assert_eq!(meta.slot(Slot::B).version(), v(2, 0, 0));
    assert_eq!(meta.slot(Slot::A).state(), SlotState::Good);
    commit(&mut dev, &mut meta).unwrap();
    let loaded = load(&mut dev).unwrap();
    assert_eq!(loaded.active(), Slot::B);
    assert_eq!(loaded.generation(), 2);
    assert_eq!(loaded.slot(Slot::B).version(), v(2, 0, 0));

    let mut meta = loaded;
    let decision = on_boot(&mut meta, |slot, _| slot == Slot::A).unwrap();
    assert!(matches!(
        decision,
        BootDecision::Boot {
            slot: Slot::A,
            pending: false,
            changed: true
        }
    ));
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Bad);
    commit(&mut dev, &mut meta).unwrap();
    let mut meta = load(&mut dev).unwrap();
    let target = begin_update(&mut meta, v(3, 0, 0), 3, 300, sha(3)).unwrap();
    assert_eq!(target, Slot::B);
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Pending);
    assert_eq!(meta.slot(Slot::B).version(), v(3, 0, 0));
}

#[test]
fn pending_boot_uses_tries_then_falls_back_without_confirmation() {
    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    let target = begin_update(&mut meta, v(2, 0, 0), 2, 200, sha(2)).unwrap();
    commit(&mut dev, &mut meta).unwrap();
    assert_eq!(target, Slot::B);

    for expected_tries in [2, 1, 0] {
        let mut meta = load(&mut dev).unwrap();
        let decision = on_boot(&mut meta, ok_all).unwrap();
        assert_eq!(
            decision,
            BootDecision::Boot {
                slot: Slot::B,
                pending: true,
                changed: true
            }
        );
        assert_eq!(meta.slot(Slot::B).tries_left(), expected_tries);
        assert!(decision.changed());
        commit(&mut dev, &mut meta).unwrap();
    }

    let mut meta = load(&mut dev).unwrap();
    assert_eq!(meta.slot(Slot::B).tries_left(), 0);
    let decision = on_boot(&mut meta, ok_all).unwrap();
    assert_eq!(
        decision,
        BootDecision::Boot {
            slot: Slot::A,
            pending: false,
            changed: true
        }
    );
    assert_eq!(meta.active(), Slot::A);
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Bad);
    commit(&mut dev, &mut meta).unwrap();
    let meta = load(&mut dev).unwrap();
    assert_eq!(meta.slot(Slot::A).state(), SlotState::Good);
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Bad);
}

#[test]
fn corrupt_pending_slot_falls_back_immediately() {
    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    begin_update(&mut meta, v(2, 0, 0), 2, 200, sha(2)).unwrap();
    commit(&mut dev, &mut meta).unwrap();
    let mut meta = load(&mut dev).unwrap();
    let mut checked = Vec::new();
    let decision = on_boot(&mut meta, |slot, _| {
        checked.push(slot);
        slot == Slot::A
    })
    .unwrap();
    assert_eq!(checked, [Slot::B, Slot::A]);
    assert_eq!(
        decision,
        BootDecision::Boot {
            slot: Slot::A,
            pending: false,
            changed: true
        }
    );
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Bad);
    assert_eq!(meta.active(), Slot::A);
    commit(&mut dev, &mut meta).unwrap();
    let mut meta = load(&mut dev).unwrap();
    let decision = on_boot(&mut meta, ok_all).unwrap();
    assert_eq!(
        decision,
        BootDecision::Boot {
            slot: Slot::A,
            pending: false,
            changed: false
        }
    );
}

#[test]
fn confirm_marks_slot_good_and_keeps_next_boot_stable() {
    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    begin_update(&mut meta, v(2, 0, 0), 2, 200, sha(2)).unwrap();
    commit(&mut dev, &mut meta).unwrap();

    let mut meta = load(&mut dev).unwrap();
    let decision = on_boot(&mut meta, ok_all).unwrap();
    assert!(matches!(
        decision,
        BootDecision::Boot {
            slot: Slot::B,
            pending: true,
            ..
        }
    ));
    assert_eq!(confirm(&mut meta, Slot::A), Err(AbError::SlotNotActive));
    confirm(&mut meta, Slot::B).unwrap();
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Good);
    assert_eq!(meta.slot(Slot::B).tries_left(), 0);
    confirm(&mut meta, Slot::B).unwrap();
    commit(&mut dev, &mut meta).unwrap();

    let mut meta = load(&mut dev).unwrap();
    let decision = on_boot(&mut meta, ok_all).unwrap();
    assert_eq!(
        decision,
        BootDecision::Boot {
            slot: Slot::B,
            pending: false,
            changed: false
        }
    );
    assert_eq!(meta.slot(Slot::A).state(), SlotState::Good);
    let target = begin_update(&mut meta, v(3, 0, 0), 3, 300, sha(3)).unwrap();
    assert_eq!(target, Slot::A);
    assert_eq!(meta.active(), Slot::A);
    assert_eq!(meta.slot(Slot::A).state(), SlotState::Pending);
    commit(&mut dev, &mut meta).unwrap();
    let loaded = load(&mut dev).unwrap();
    assert_eq!(loaded.slot(Slot::B).version(), v(2, 0, 0));
}

#[test]
fn corrupt_active_good_slot_falls_back_or_enters_recovery() {
    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    let target = begin_update(&mut meta, v(2, 0, 0), 2, 200, sha(2)).unwrap();
    assert_eq!(target, Slot::B);
    confirm(&mut meta, Slot::B).unwrap();
    commit(&mut dev, &mut meta).unwrap();

    let mut meta = load(&mut dev).unwrap();
    let decision = on_boot(&mut meta, |slot, _| slot == Slot::A).unwrap();
    assert_eq!(
        decision,
        BootDecision::Boot {
            slot: Slot::A,
            pending: false,
            changed: true
        }
    );
    assert_eq!(meta.slot(Slot::B).state(), SlotState::Bad);
    assert_eq!(meta.active(), Slot::A);
    commit(&mut dev, &mut meta).unwrap();

    let mut meta = load(&mut dev).unwrap();
    let decision = on_boot(&mut meta, |_, _| false).unwrap();
    assert_eq!(decision, BootDecision::Recovery { changed: true });
    assert!(meta.recovery());
    assert_eq!(meta.slot(Slot::A).state(), SlotState::Bad);
    commit(&mut dev, &mut meta).unwrap();
    let mut meta = load(&mut dev).unwrap();
    assert_eq!(
        on_boot(&mut meta, ok_all).unwrap(),
        BootDecision::Recovery { changed: false }
    );
}

#[test]
fn update_preconditions_and_recovery_flag() {
    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    meta.set_recovery(true);
    assert_eq!(
        begin_update(&mut meta, v(2, 0, 0), 2, 200, sha(2)),
        Err(AbError::RecoveryActive)
    );
    assert_eq!(confirm(&mut meta, Slot::A), Err(AbError::RecoveryActive));
    assert_eq!(
        on_boot(&mut meta, ok_all).unwrap(),
        BootDecision::Recovery { changed: false }
    );

    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    meta.set_slot(Slot::A, meta.slot(Slot::A).changed_state(SlotState::Bad, 0))
        .unwrap();
    assert_eq!(
        begin_update(&mut meta, v(2, 0, 0), 2, 200, sha(2)),
        Err(AbError::SlotNotGood)
    );
    let mut dev = MemDev::new();
    let mut meta = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    let good_b = SlotInfo::good(v(2, 0, 0), 2, 200, sha(2));
    meta.set_slot(
        Slot::B,
        good_b.changed_state(SlotState::Pending, MAX_BOOT_TRIES),
    )
    .unwrap();
    assert_eq!(
        begin_update(&mut meta, v(3, 0, 0), 3, 300, sha(3)),
        Err(AbError::SlotPending)
    );
    let mut meta = format(&mut MemDev::new(), v(1, 0, 0), 1, 100, sha(1)).unwrap();
    confirm(&mut meta, Slot::A).unwrap();
    meta.set_slot(Slot::A, meta.slot(Slot::A).changed_state(SlotState::Bad, 0))
        .unwrap();
    assert_eq!(confirm(&mut meta, Slot::A), Err(AbError::SlotNotPending));
    let mut meta = format(&mut MemDev::new(), v(1, 0, 0), 1, 100, sha(1)).unwrap();
    assert_eq!(
        begin_update(&mut meta, v(2, 0, 0), 0, 200, sha(2)),
        Err(AbError::BadSlotFields(Slot::B))
    );
    assert_eq!(meta.active(), Slot::A);
}

#[test]
fn repeated_update_and_rollback_cycles_stay_consistent() {
    let mut dev = MemDev::new();
    let _ = format(&mut dev, v(1, 0, 0), 1, 100, sha(1)).unwrap();
    let mut expected_active = Slot::A;
    for i in 2..=25u16 {
        let mut meta_now = load(&mut dev).unwrap();
        let target = begin_update(
            &mut meta_now,
            v(i, 0, 0),
            u64::from(i),
            100 + u64::from(i),
            sha(i as u8),
        )
        .unwrap();
        assert_ne!(target, expected_active);
        commit(&mut dev, &mut meta_now).unwrap();

        let mut meta_now = load(&mut dev).unwrap();
        let decision = on_boot(&mut meta_now, ok_all).unwrap();
        assert!(matches!(
            decision,
            BootDecision::Boot {
                slot,
                pending: true,
                ..
            } if slot == target
        ));
        if i % 3 == 0 {
            commit(&mut dev, &mut meta_now).unwrap();
            for _ in 0..MAX_BOOT_TRIES - 1 {
                let mut m = load(&mut dev).unwrap();
                let d = on_boot(&mut m, ok_all).unwrap();
                assert!(matches!(d, BootDecision::Boot { pending: true, .. }));
                commit(&mut dev, &mut m).unwrap();
            }
            let mut m = load(&mut dev).unwrap();
            let d = on_boot(&mut m, ok_all).unwrap();
            assert!(matches!(
                d,
                BootDecision::Boot {
                    slot,
                    pending: false,
                    ..
                } if slot == expected_active
            ));
            commit(&mut dev, &mut m).unwrap();
        } else {
            confirm(&mut meta_now, target).unwrap();
            commit(&mut dev, &mut meta_now).unwrap();
            expected_active = target;
        }
        let mut m = load(&mut dev).unwrap();
        let d = on_boot(&mut m, ok_all).unwrap();
        assert!(matches!(
            d,
            BootDecision::Boot {
                slot,
                pending: false,
                ..
            } if slot == expected_active
        ));
    }
    let loaded = load(&mut dev).unwrap();
    assert_eq!(loaded.active(), expected_active);
    assert_eq!(loaded.slot(expected_active).state(), SlotState::Good);
}
