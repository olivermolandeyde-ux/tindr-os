// SPDX-License-Identifier: Apache-2.0
//! The data disk of the `storage` test: marked here, on the host, and read back here.

use std::path::Path;
use zelqa_store::{BLOCK_SIZE, Block, Blocks, Error, Store, archive};

const DISK_BYTES: usize = 8 * 1024 * 1024;

struct Image(Vec<u8>);

impl Blocks for Image {
    fn read(&mut self, at: u64, out: &mut Block) -> Result<(), Error> {
        let from = at as usize * BLOCK_SIZE;
        out.copy_from_slice(self.0.get(from..from + BLOCK_SIZE).ok_or(Error::Io)?);
        Ok(())
    }
    fn write(&mut self, at: u64, data: &Block) -> Result<(), Error> {
        let from = at as usize * BLOCK_SIZE;
        let into = self.0.get_mut(from..from + BLOCK_SIZE).ok_or(Error::Io)?;
        into.copy_from_slice(data);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn count(&self) -> u64 {
        (self.0.len() / BLOCK_SIZE) as u64
    }
}

/// A new, marked disk with nothing saved on it.
pub fn new_disk(path: &Path) -> Result<(), String> {
    let mut image = Image(vec![0; DISK_BYTES]);
    Store::mark(&mut image).map_err(|e| format!("mark the data disk: {e:?}"))?;
    std::fs::write(path, image.0).map_err(|e| format!("write {}: {e}", path.display()))
}

/// How many files and folders the newest picture on the disk holds; an error when it
/// holds none of what the file manager makes.
pub fn saved_files(path: &Path) -> Result<usize, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let picture = Store::open(Image(bytes))
        .and_then(|mut s| s.load())
        .map_err(|e| format!("the data disk: {e:?}"))?
        .ok_or("nothing was saved on the data disk")?;
    let entries = archive::entries(&picture).ok_or("the saved picture cannot be read")?;
    let choices = entries.iter().find(|e| e.path == ".innstillinger");
    let text = choices
        .and_then(|e| e.data)
        .ok_or("the settings were not saved")?;
    if !String::from_utf8_lossy(text).contains("varsler=0\n") {
        return Err("the saved settings lack the choice made".into());
    }
    Ok(entries.len())
}
