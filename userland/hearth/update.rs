// SPDX-License-Identifier: Apache-2.0
//! Hearth boot selection, update confirmation and recovery mode (M15 T6/T9).
//!
//! Before starting services, Hearth opens the virtio-blk device, loads the
//! A/B metadata, runs `zelqa_update::ab::on_boot` with a real slot image
//! verification callback, commits any changed tries/fallback, and hands the
//! selected ZELSYS1 image to the kernel through `SYS_SYSTEM_SET`. A Pending
//! slot keeps the device open until Hearth has started the other services;
//! then `confirm` marks it Good and commits before the device is released to
//! the virtio-blk driver. When both slots fail or the recovery flag is set,
//! Hearth runs a minimal serial recovery menu that lists the slot versions
//! and accepts `a`, `b`, `boot`, `reinstall` and `list` commands.

use crate::disk::{Ready, setup};
use alloc::format;
use alloc::vec::Vec;
use zelqa_rt::{DevInfo, dev_list, dev_open, say, syscall, SYS_SYSTEM_SET};
use zelqa_update::ab as abmeta;
use zelqa_update::ab::{AbMetadata, BootDecision, Slot, SlotInfo, SlotState};
use zelqa_update::{Version, sha256};

/// Device handle and metadata retained while a Pending slot awaits confirm.
pub struct BootUpdate {
    handle: u64,
    ready: Ready,
    meta: AbMetadata,
    slot: Slot,
}

impl BootUpdate {
    pub fn slot(&self) -> Slot {
        self.slot
    }

    /// Confirms the Pending active slot as Good, commits metadata and releases
    /// the block device so the normal virtio-blk driver can open it.
    pub fn confirm(self) -> Result<(), &'static str> {
        let mut ready = self.ready;
        let mut meta = self.meta;
        crate::ab::confirm_meta(&mut ready, &mut meta, self.slot)?;
        zelqa_rt::close(self.handle);
        Ok(())
    }
}

pub enum BootSelection {
    /// No valid A/B metadata on this disk (normal boot or unrelated disk).
    Skipped,
    /// A slot image was installed as `/system`; `update` is `Some` while the
    /// chosen slot still needs confirmation.
    Booted {
        slot: Slot,
        pending: bool,
        fallback: bool,
        update: Option<BootUpdate>,
    },
}

pub fn slot_name(slot: Slot) -> &'static str {
    match slot {
        Slot::A => "A",
        Slot::B => "B",
    }
}

fn state_name(state: SlotState) -> &'static str {
    match state {
        SlotState::Empty => "Empty",
        SlotState::Good => "Good",
        SlotState::Pending => "Pending",
        SlotState::Bad => "Bad",
    }
}

fn open_block() -> Result<Option<(u64, Ready)>, &'static str> {
    let mut index = 0u64;
    loop {
        let mut info = DevInfo::default();
        let rc = dev_list(index, &mut info);
        if rc == zelqa_rt::ERR_NOT_FOUND {
            return Ok(None);
        }
        if rc != 0 {
            return Err("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || (info.device != 0x1001 && info.device != 0x1042) {
            continue;
        }
        let handle = dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match setup(handle) {
            Ok(Some(ready)) => return Ok(Some((handle, ready))),
            Ok(None) => {
                zelqa_rt::close(handle);
            }
            Err(why) => {
                zelqa_rt::close(handle);
                return Err(why);
            }
        }
    }
}

fn install_system(slot: Slot, image: &[u8]) -> u64 {
    syscall(
        SYS_SYSTEM_SET,
        slot.index() as u64,
        image.as_ptr() as u64,
        image.len() as u64,
        0,
    )
}

fn print_slots(meta: &AbMetadata) {
    for slot in [Slot::A, Slot::B] {
        let info = meta.slot(slot);
        say(&format!(
            "recovery: slot {} version {} state {}\n",
            slot_name(slot),
            info.version().to_text(),
            state_name(info.state())
        ));
    }
    say(&format!(
        "recovery: active slot {}\n",
        slot_name(meta.active())
    ));
    say(&format!("recovery: flag {}\n", meta.recovery()));
}

/// Reads one newline-terminated command from the serial console.
fn read_command() -> Vec<u8> {
    let mut line = Vec::new();
    loop {
        let mut buf = [0u8; 32];
        let rc = zelqa_rt::tty_read(&mut buf);
        if rc != 0 && rc != zelqa_rt::ERR_AGAIN && rc < 64 {
            for &byte in &buf[..rc as usize] {
                if byte == b'\n' || byte == b'\r' {
                    if byte == b'\r' {
                        continue;
                    }
                    return line;
                }
                if line.len() < 32 {
                    line.push(byte);
                }
            }
        }
        zelqa_rt::yield_now();
    }
}

/// Minimal recovery mode: shows slot versions, lets the user pick a slot and
/// either boot it or reinstall a fresh recovery image into it.
fn recovery_menu(
    ready: &mut Ready,
    meta: &mut AbMetadata,
) -> Result<(Slot, Vec<u8>), &'static str> {
    say("recovery: mode\n");
    print_slots(meta);
    say("recovery: commands: a, b, boot, reinstall, list\n");
    say("recovery: ready\n");
    let mut selected = meta.active();
    loop {
        say("recovery: prompt\n");
        let line = read_command();
        let cmd = core::str::from_utf8(&line).unwrap_or("").trim();
        if cmd.eq_ignore_ascii_case("a") {
            selected = Slot::A;
            say("recovery: selected slot A\n");
        } else if cmd.eq_ignore_ascii_case("b") {
            selected = Slot::B;
            say("recovery: selected slot B\n");
        } else if cmd.eq_ignore_ascii_case("list") {
            say("recovery: list\n");
            print_slots(meta);
        } else if cmd.eq_ignore_ascii_case("reinstall") {
            let version = Version {
                major: 1,
                minor: 0,
                patch: 0,
            };
            let build_id = 0x2001;
            let image = crate::ab::sample_image(version, build_id)?;
            crate::ab::write_slot(ready, selected, &image)?;
            let info = SlotInfo::good(
                version,
                build_id,
                image.len() as u64,
                sha256(&image),
            );
            meta.set_slot(selected, info)
                .map_err(|_| "recovery metadata update failed")?;
            meta.set_active(selected);
            meta.set_recovery(false);
            crate::ab::commit_meta(ready, meta)?;
            say(&format!(
                "recovery: reinstalled slot {} version 1.0.0\n",
                slot_name(selected)
            ));
            return Ok((selected, image));
        } else if cmd.eq_ignore_ascii_case("boot") {
            let info = meta.slot(selected);
            if info.state() != SlotState::Empty
                && crate::ab::slot_matches(ready, selected, &info)
            {
                let good = info.changed_state(SlotState::Good, 0);
                meta.set_slot(selected, good)
                    .map_err(|_| "recovery metadata update failed")?;
                meta.set_active(selected);
                meta.set_recovery(false);
                crate::ab::commit_meta(ready, meta)?;
                let image = crate::ab::read_slot(ready, selected, info.image_len())?;
                say(&format!(
                    "recovery: booting slot {}\n",
                    slot_name(selected)
                ));
                return Ok((selected, image));
            }
            say(&format!(
                "recovery: slot {} is not valid\n",
                slot_name(selected)
            ));
        } else {
            say("recovery: unknown command\n");
        }
    }
}

/// Reads A/B metadata, makes the boot choice and installs `/system`.
pub fn prepare() -> Result<BootSelection, &'static str> {
    let Some((handle, mut ready)) = open_block()? else {
        return Ok(BootSelection::Skipped);
    };
    let mut meta = match crate::ab::load_meta(&mut ready) {
        Ok(meta) => meta,
        Err(_) => {
            zelqa_rt::close(handle);
            return Ok(BootSelection::Skipped);
        }
    };
    let previous = meta.active();
    let decision = {
        let mut verify = |slot: Slot, info: &SlotInfo| {
            crate::ab::slot_matches(&mut ready, slot, info)
        };
        match abmeta::on_boot(&mut meta, &mut verify) {
            Ok(decision) => decision,
            Err(_) => {
                zelqa_rt::close(handle);
                return Err("A/B boot decision failed");
            }
        }
    };
    if decision.changed() && crate::ab::commit_meta(&mut ready, &mut meta).is_err() {
        zelqa_rt::close(handle);
        return Err("A/B boot metadata commit failed");
    }
    match decision {
        BootDecision::Recovery { .. } => {
            let (slot, image) = match recovery_menu(&mut ready, &mut meta) {
                Ok(choice) => choice,
                Err(why) => {
                    zelqa_rt::close(handle);
                    return Err(why);
                }
            };
            if install_system(slot, &image) != 0 {
                zelqa_rt::close(handle);
                return Err("kernel refused the recovery system image");
            }
            zelqa_rt::close(handle);
            Ok(BootSelection::Booted {
                slot,
                pending: false,
                fallback: false,
                update: None,
            })
        }
        BootDecision::Boot { slot, pending, .. } => {
            let len = meta.slot(slot).image_len();
            let image = match crate::ab::read_slot(&mut ready, slot, len) {
                Ok(image) => image,
                Err(why) => {
                    zelqa_rt::close(handle);
                    return Err(why);
                }
            };
            if install_system(slot, &image) != 0 {
                zelqa_rt::close(handle);
                return Err("kernel refused the selected system image");
            }
            let fallback = slot != previous;
            if pending {
                Ok(BootSelection::Booted {
                    slot,
                    pending: true,
                    fallback,
                    update: Some(BootUpdate {
                        handle,
                        ready,
                        meta,
                        slot,
                    }),
                })
            } else {
                zelqa_rt::close(handle);
                Ok(BootSelection::Booted {
                    slot,
                    pending: false,
                    fallback,
                    update: None,
                })
            }
        }
    }
}
