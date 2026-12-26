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
    // It holds one large file from the start, which the machine must read in and write
    // out again unharmed. Its name is hidden, so that no window shows it.
    let large = large_file();
    let mut picture = archive::empty();
    let entry = archive::Entry {
        path: LARGE,
        data: Some(&large),
    };
    if !archive::push(&mut picture, &entry) {
        return Err("the large file could not be put on the data disk".into());
    }
    Store::mark(&mut image)
        .and_then(|mut store| store.save(&picture))
        .map_err(|e| format!("mark the data disk: {e:?}"))?;
    std::fs::write(path, image.0).map_err(|e| format!("write {}: {e}", path.display()))
}

/// The pictures the picture viewer's test has in `/home/Bilder`.
pub const PICTURES: [(&str, &[u8]); 5] = [
    (
        "fjell-1.png",
        include_bytes!("../testdata/bilder/fjell-1.png"),
    ),
    (
        "fjell-2.png",
        include_bytes!("../testdata/bilder/fjell-2.png"),
    ),
    (
        "fjell-3.png",
        include_bytes!("../testdata/bilder/fjell-3.png"),
    ),
    (
        "fjell-4.png",
        include_bytes!("../testdata/bilder/fjell-4.png"),
    ),
    (
        "fjell-5.png",
        include_bytes!("../testdata/bilder/fjell-5.png"),
    ),
];

/// A disk that has [`PICTURES`] saved on it, as if the user had put them there.
pub fn disk_with_pictures(path: &Path) -> Result<(), String> {
    let mut picture = archive::empty();
    let folder = archive::Entry {
        path: "Bilder",
        data: None,
    };
    let mut kept = archive::push(&mut picture, &folder);
    // Somebody has used this disk before: no welcome comes by itself.
    let chosen = archive::Entry {
        path: ".innstillinger",
        data: Some(b""),
    };
    kept &= archive::push(&mut picture, &chosen);
    for (name, data) in PICTURES {
        let path = format!("Bilder/{name}");
        let entry = archive::Entry {
            path: &path,
            data: Some(data),
        };
        kept &= archive::push(&mut picture, &entry);
    }
    let mut image = Image(vec![0; DISK_BYTES]);
    let saved = Store::mark(&mut image).and_then(|mut store| store.save(&picture));
    saved.map_err(|e| format!("fill the data disk: {e:?}"))?;
    if !kept {
        return Err("a picture could not be put on the data disk".into());
    }
    std::fs::write(path, image.0).map_err(|e| format!("write {}: {e}", path.display()))
}

/// The password of the user on [`disk_with_user`].
pub const PASSWORD: &str = "tindved";

/// A disk that has a user with [`PASSWORD`], made as the machine would have made them.
pub fn disk_with_user(path: &Path) -> Result<(), String> {
    let user = zelqa_user::User::new("Oliver", PASSWORD, *b"ZELQA test salt!")
        .map_err(|e| format!("make the user: {e:?}"))?;
    let record = user.record();
    let mut picture = archive::empty();
    let mut kept = true;
    for (path, data) in [
        (".innstillinger", "bruker=1\n"),
        (".bruker", record.as_str()),
    ] {
        let entry = archive::Entry {
            path,
            data: Some(data.as_bytes()),
        };
        kept &= archive::push(&mut picture, &entry);
    }
    let mut image = Image(vec![0; DISK_BYTES]);
    let saved = Store::mark(&mut image).and_then(|mut store| store.save(&picture));
    saved.map_err(|e| format!("fill the data disk: {e:?}"))?;
    if !kept {
        return Err("the user could not be put on the data disk".into());
    }
    std::fs::write(path, image.0).map_err(|e| format!("write {}: {e}", path.display()))
}

const LARGE: &str = ".stor";

/// A file much larger than one read used to take, with bytes that tell their place.
fn large_file() -> Vec<u8> {
    (0..1_500_000u32).map(|i| (i ^ (i >> 11)) as u8).collect()
}

/// The disk holds a user, and the password is nowhere in what is on it.
pub fn kept_user(path: &Path, password: &str) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let picture = Store::open(Image(bytes))
        .and_then(|mut s| s.load())
        .map_err(|e| format!("the data disk: {e:?}"))?
        .ok_or("nothing was saved on the data disk")?;
    let entries = archive::entries(&picture).ok_or("the saved picture cannot be read")?;
    let user = entries.iter().find(|e| e.path == ".bruker");
    let record = user.and_then(|e| e.data).ok_or("no user was saved")?;
    let record = std::str::from_utf8(record).map_err(|_| "the record is no text")?;
    if !zelqa_user::User::read(record).is_some_and(|u| u.verify(password)) {
        return Err("the saved user does not have the password typed".into());
    }
    let holds = |data: &[u8]| {
        data.windows(password.len())
            .any(|w| w == password.as_bytes())
    };
    if entries.iter().filter_map(|e| e.data).any(holds) {
        return Err("the password itself is on the disk".into());
    }
    Ok(())
}

/// Whether the choices on the disk say that the first welcome is not over.
pub fn welcome_waits(path: &Path) -> Result<bool, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let picture = Store::open(Image(bytes))
        .and_then(|mut s| s.load())
        .map_err(|e| format!("the data disk: {e:?}"))?
        .ok_or("nothing was saved on the data disk")?;
    let entries = archive::entries(&picture).ok_or("the saved picture cannot be read")?;
    let choices = entries.iter().find(|e| e.path == ".innstillinger");
    let text = choices.and_then(|e| e.data).unwrap_or_default();
    Ok(String::from_utf8_lossy(text).contains("velkomst=venter\n"))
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
    let large = entries.iter().find(|e| e.path == LARGE);
    if large.and_then(|e| e.data) != Some(large_file().as_slice()) {
        return Err("the large file did not come through the machine unharmed".into());
    }
    let choices = entries.iter().find(|e| e.path == ".innstillinger");
    let text = choices
        .and_then(|e| e.data)
        .ok_or("the settings were not saved")?;
    if !String::from_utf8_lossy(text).contains("varsler=0\n") {
        return Err("the saved settings lack the choice made".into());
    }
    if String::from_utf8_lossy(text).contains("velkomst=") {
        return Err("the welcome was skipped, and is still marked as waiting".into());
    }
    if entries
        .iter()
        .any(|e| e.path == ".klar" || e.path == ".disk")
    {
        return Err("the mark of the restored files was saved".into());
    }
    Ok(entries.len())
}
