// SPDX-License-Identifier: Apache-2.0
//! A/B system disk operations over the shared virtio-blk device (M15 T5).
//!
//! Used by `userland/installer` and the virtio-blk driver's A/B mode. All
//! metadata logic comes from `zelqa_update::ab`; slot image bytes are written
//! and read with 4096-byte virtio-blk requests from `zelqa_update::disk`.

use crate::disk::{Ready, block_request, request};
use alloc::vec::Vec;
use zelqa_update::ab::{
    self, AbError, AbMetadata, MAX_BOOT_TRIES, META_SECTOR_SIZE, MetaDevice, Slot, SlotState,
};
use zelqa_update::disk::{BLOCK_SIZE, SLOT_BYTES, slot_block};
use zelqa_update::{Error as ImageError, SystemBuilder, SystemImage, Version, sha256};

struct AbDisk<'a> {
    ready: &'a mut Ready,
}

impl MetaDevice for AbDisk<'_> {
    fn read_sector(&mut self, lba: u64, out: &mut [u8; META_SECTOR_SIZE]) -> Result<(), AbError> {
        request(self.ready, false, lba, out, true).map_err(|_| AbError::Io)
    }
    fn write_sector(&mut self, lba: u64, data: &[u8; META_SECTOR_SIZE]) -> Result<(), AbError> {
        let mut copy = *data;
        request(self.ready, true, lba, &mut copy, true).map_err(|_| AbError::Io)
    }
}

fn image_error(_: ImageError) -> &'static str {
    "system image is invalid"
}

/// Loads the current A/B metadata from the disk.
pub fn load_meta(ready: &mut Ready) -> Result<AbMetadata, &'static str> {
    let mut disk = AbDisk { ready };
    ab::load(&mut disk).map_err(|_| "A/B metadata load failed")
}

/// Writes one validated ZELSYS1 image to `slot` using 4096-byte requests.
pub fn write_slot(ready: &mut Ready, slot: Slot, image: &[u8]) -> Result<(), &'static str> {
    SystemImage::parse(image).map_err(image_error)?;
    if image.len() as u64 > SLOT_BYTES {
        return Err("system image does not fit the slot");
    }
    let base = slot_block(slot);
    let blocks = image.len().div_ceil(BLOCK_SIZE) as u64;
    for index in 0..blocks {
        let start = (index as usize) * BLOCK_SIZE;
        let end = (start + BLOCK_SIZE).min(image.len());
        let mut block = [0u8; BLOCK_SIZE];
        block[..end - start].copy_from_slice(&image[start..end]);
        block_request(ready, base + index, true, &mut block)?;
    }
    Ok(())
}

/// Reads `len` bytes from `slot` and validates them as a ZELSYS1 image.
pub fn read_slot(ready: &mut Ready, slot: Slot, len: u64) -> Result<Vec<u8>, &'static str> {
    if len == 0 || len > SLOT_BYTES {
        return Err("slot image length is out of range");
    }
    let base = slot_block(slot);
    let blocks = len.div_ceil(BLOCK_SIZE as u64) as u64;
    let mut out = Vec::with_capacity(len as usize);
    for index in 0..blocks {
        let mut block = [0u8; BLOCK_SIZE];
        block_request(ready, base + index, false, &mut block)?;
        let take = (len - out.len() as u64).min(BLOCK_SIZE as u64) as usize;
        out.extend_from_slice(&block[..take]);
    }
    Ok(out)
}

/// Formats a fresh disk: writes `image` to slot A, then commits A/B metadata
/// with slot A Good, slot B Empty and A active. Writing the image first means
/// metadata can never point at an unwritten slot.
pub fn install_first(
    ready: &mut Ready,
    version: Version,
    build_id: u64,
    image: &[u8],
) -> Result<AbMetadata, &'static str> {
    let parsed = SystemImage::parse(image).map_err(image_error)?;
    if parsed.version() != version || parsed.build_id() != build_id {
        return Err("system image metadata does not match the install arguments");
    }
    write_slot(ready, Slot::A, image)?;
    let sha = sha256(image);
    let mut disk = AbDisk { ready };
    ab::format(
        &mut disk,
        version,
        build_id,
        image.len() as u64,
        sha,
    )
    .map_err(|_| "A/B metadata format failed")
}

/// Writes an update to the inactive slot and commits metadata with that slot
/// Pending and active. The image bytes are written before the commit.
pub fn install_update(
    ready: &mut Ready,
    version: Version,
    build_id: u64,
    image: &[u8],
) -> Result<Slot, &'static str> {
    let parsed = SystemImage::parse(image).map_err(image_error)?;
    if parsed.version() != version || parsed.build_id() != build_id {
        return Err("system image metadata does not match the update arguments");
    }
    let mut meta = load_meta(ready)?;
    let target = ab::begin_update(
        &mut meta,
        version,
        build_id,
        image.len() as u64,
        sha256(image),
    )
    .map_err(|_| "A/B begin_update failed")?;
    write_slot(ready, target, image)?;
    let mut disk = AbDisk { ready };
    ab::commit(&mut disk, &mut meta).map_err(|_| "A/B metadata commit failed")?;
    Ok(target)
}

/// Reads a non-empty slot from disk and checks its bytes, SHA-256, build id
/// and version against the metadata record.
pub fn verify_slot(
    ready: &mut Ready,
    meta: &AbMetadata,
    slot: Slot,
) -> Result<Version, &'static str> {
    let info = meta.slot(slot);
    if info.state() == SlotState::Empty {
        return Err("slot is Empty");
    }
    let bytes = read_slot(ready, slot, info.image_len())?;
    if sha256(&bytes) != info.image_sha256() {
        return Err("slot image SHA-256 does not match the metadata");
    }
    let image = SystemImage::parse(&bytes).map_err(|_| "slot image failed validation")?;
    if image.version() != info.version() || image.build_id() != info.build_id() {
        return Err("slot image metadata does not match the A/B record");
    }
    Ok(image.version())
}

/// True when the image stored in `slot` matches the metadata record and is a
/// valid ZELSYS1 image. Used as the `on_boot` verification callback.
#[allow(dead_code)]
pub fn slot_matches(ready: &mut Ready, slot: Slot, info: &zelqa_update::ab::SlotInfo) -> bool {
    if info.image_len() == 0 {
        return false;
    }
    let Ok(bytes) = read_slot(ready, slot, info.image_len()) else {
        return false;
    };
    if sha256(&bytes) != info.image_sha256() {
        return false;
    }
    match SystemImage::parse(&bytes) {
        Ok(image) => {
            image.version() == info.version() && image.build_id() == info.build_id()
        }
        Err(_) => false,
    }
}

/// Commits updated metadata to the disk.
#[allow(dead_code)]
pub fn commit_meta(ready: &mut Ready, meta: &mut AbMetadata) -> Result<(), &'static str> {
    let mut disk = AbDisk { ready };
    ab::commit(&mut disk, meta).map_err(|_| "A/B metadata commit failed")
}

/// Confirms the active Pending slot as Good and commits the change.
#[allow(dead_code)]
pub fn confirm_meta(
    ready: &mut Ready,
    meta: &mut AbMetadata,
    slot: Slot,
) -> Result<(), &'static str> {
    ab::confirm(meta, slot).map_err(|_| "A/B confirm failed")?;
    commit_meta(ready, meta)
}

/// Builds a small deterministic ZELSYS1 image for install/update tests.
pub fn sample_image(version: Version, build_id: u64) -> Result<Vec<u8>, &'static str> {
    let mut builder = SystemBuilder::new(version, build_id)
        .map_err(|_| "system image builder refused the version")?;
    let version_text = version.to_text();
    builder
        .add("etc/version", version_text.as_bytes())
        .map_err(|_| "system image add version failed")?;
    builder
        .add("hello.txt", b"hello from zelsys\n")
        .map_err(|_| "system image add hello failed")?;
    builder.build().map_err(|_| "system image build failed")
}

/// First install plus update into slot B; used by the virtio-blk driver's
/// A/B mode to exercise the shared update code on the real device.
pub fn smoke(ready: &mut Ready) -> Result<(), &'static str> {
    let v1 = Version {
        major: 1,
        minor: 0,
        patch: 0,
    };
    let image1 = sample_image(v1, 0x1001)?;
    let meta = install_first(ready, v1, 0x1001, &image1)?;
    if meta.active() != Slot::A
        || meta.slot(Slot::A).state() != SlotState::Good
        || meta.slot(Slot::B).state() != SlotState::Empty
    {
        return Err("first install did not produce the expected A/B metadata");
    }
    let loaded = load_meta(ready)?;
    if verify_slot(ready, &loaded, Slot::A)? != v1 {
        return Err("slot A did not verify after install");
    }
    let v2 = Version {
        major: 2,
        minor: 0,
        patch: 0,
    };
    let image2 = sample_image(v2, 0x1002)?;
    let target = install_update(ready, v2, 0x1002, &image2)?;
    if target != Slot::B {
        return Err("update did not target slot B");
    }
    let loaded = load_meta(ready)?;
    let b = loaded.slot(Slot::B);
    if loaded.active() != Slot::B
        || b.state() != SlotState::Pending
        || b.tries_left() != MAX_BOOT_TRIES
        || loaded.slot(Slot::A).state() != SlotState::Good
    {
        return Err("update did not produce the expected Pending metadata");
    }
    if verify_slot(ready, &loaded, Slot::B)? != v2
        || verify_slot(ready, &loaded, Slot::A)? != v1
    {
        return Err("slot images did not verify after update");
    }
    Ok(())
}
