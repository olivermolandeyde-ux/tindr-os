// SPDX-License-Identifier: Apache-2.0
//! What web sites have remembered here from one visit to the next: cookies, and what
//! their scripts put in `localStorage`. It lies in the app's own folder, and an app that
//! empties the file of cookies has it all forgotten.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use zelqa_fetch::Url;
use zelqa_fetch::cookies::{Asker, Cookies, Jar};
use zelqa_page::Keeper;

use crate::host::{Status, System};

/// The file of cookies, and what the names of those of single sites begin with.
const COOKIES: &str = "kapsler";
const STORE: &str = "lager-";
/// How much one site may keep, in bytes, and how many sites at the most.
const MOST: usize = 5 << 20;
/// How much of it is written down. The home folder is 4 MiB and the reader's own files
/// come first: a site with more than its part keeps it only while the program runs, and
/// those that have been away the longest make room for the others.
const MOST_WRITTEN: usize = 1 << 20;
const MOST_OF_ALL: usize = 3 << 19;
const MOST_SITES: usize = 200;
/// The file with the names of the sites, the one that wrote last at the end.
const ORDER: &str = "rekke";
/// How long after a change it is written, in nanoseconds: several come together. Longer
/// after a time it could not be.
const SOON: i64 = 300_000_000;
const LATER: i64 = 10_000_000_000;

type Store = BTreeMap<String, String>;

#[derive(Debug, Default)]
struct Stores {
    /// By where they are from; with whether they have changed since they were written.
    lasting: BTreeMap<String, (Store, bool)>,
    /// Those that end with the program.
    passing: BTreeMap<String, Store>,
}

#[derive(Debug, Default)]
pub(crate) struct Kept {
    folder: String,
    jar: Rc<RefCell<Jar>>,
    stores: Rc<RefCell<Stores>>,
    read: bool,
    /// When what has changed is to be written.
    due: Option<i64>,
}

/// The name of what an address and all others from the same place have.
fn origin(url: &Url) -> String {
    let scheme = if url.secure { "https" } else { "http" };
    format!("{scheme}-{}-{}", url.host, url.port)
}

fn written(store: &Store) -> String {
    let safe = |text: &str| {
        text.replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\t', "\\t")
    };
    let each = store.iter();
    each.map(|(k, v)| format!("{}\t{}\n", safe(k), safe(v)))
        .collect()
}

fn read(text: &str) -> Store {
    let plain = |text: &str| {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            out.push(match c {
                '\\' => match chars.next() {
                    Some('n') => '\n',
                    Some('t') => '\t',
                    Some(c) => c,
                    None => break,
                },
                c => c,
            });
        }
        out
    };
    let each = text.split('\n').filter_map(|line| line.split_once('\t'));
    each.map(|(k, v)| (plain(k), plain(v))).collect()
}

fn seconds(system: &dyn System) -> u64 {
    system.wall_ms().max(0) as u64 / 1000
}

impl Kept {
    /// What lies in the app's folder at `home`.
    pub fn new(home: &str) -> Self {
        Kept {
            folder: format!("{home}/data"),
            ..Kept::default()
        }
    }

    fn file(&self, name: &str) -> String {
        format!("{}/{name}", self.folder)
    }

    fn read_cookies(&mut self, system: &mut dyn System) {
        if !core::mem::replace(&mut self.read, true) {
            let file = system.read(&self.file(COOKIES)).unwrap_or_default();
            let now = seconds(system);
            *self.jar.borrow_mut() = Jar::read(&String::from_utf8_lossy(&file), now);
        }
    }

    /// What goes along with a fetch for `asker`.
    pub fn cookies(&mut self, asker: Asker, system: &mut dyn System) -> Cookies {
        self.read_cookies(system);
        Cookies {
            jar: self.jar.clone(),
            asker,
        }
    }

    /// What the scripts of the page at `address` may ask of it.
    pub fn keeper(&mut self, address: &str, system: &mut dyn System) -> Option<Rc<dyn Keeper>> {
        let url = Url::parse(address).filter(|_| address.starts_with("http"))?;
        self.read_cookies(system);
        let name = origin(&url);
        let mut stores = self.stores.borrow_mut();
        if !stores.lasting.contains_key(&name) {
            let file = system.read(&self.file(&format!("{STORE}{name}")));
            let store = file.map(|f| read(&String::from_utf8_lossy(&f)));
            let store = store.unwrap_or_default();
            stores.lasting.insert(name.clone(), (store, false));
        }
        drop(stores);
        Some(Rc::new(Page {
            origin: name,
            url,
            jar: self.jar.clone(),
            stores: self.stores.clone(),
        }))
    }

    /// Whether something waits to be written.
    fn is_changed(&self) -> bool {
        self.jar.borrow().is_changed() || self.stores.borrow().lasting.values().any(|s| s.1)
    }

    /// When there is something to write, on the system's own clock.
    pub fn due(&self, now: i64) -> Option<i64> {
        self.is_changed().then(|| self.due.unwrap_or(now + SOON))
    }

    /// Writes what has changed, a little after it did. What could not be written is tried
    /// again later.
    pub fn save(&mut self, system: &mut dyn System) {
        if !self.is_changed() {
            self.due = None;
            return;
        }
        let now = system.monotonic_ns();
        if now < *self.due.get_or_insert(now + SOON) {
            return;
        }
        self.make_folder(system);
        let mut whole = true;
        if self.jar.borrow().is_changed() {
            let text = self.jar.borrow_mut().written(seconds(system));
            if system.write(&self.file(COOKIES), text.as_bytes()).is_err() {
                self.jar.borrow_mut().mark_changed();
                whole = false;
            }
        }
        whole &= self.save_stores(system);
        if !whole {
            system.log("nettsidenes lager ble ikke lagret, det prøves igjen");
        }
        self.due = (!whole).then_some(now + LATER);
    }

    /// The folder is there from before, or it is made now. When it cannot be, the files
    /// in it cannot be written either, and that is what is told.
    fn make_folder(&self, system: &mut dyn System) {
        if system.list(&self.folder).is_ok() {
            return;
        }
        let above = self.folder.rsplit_once('/').map_or("", |f| f.0);
        if system.list(above).is_err() {
            let _ = system.make_folder(above);
        }
        let _ = system.make_folder(&self.folder);
    }

    /// Writes the stores that have changed. False when one of them could not be.
    fn save_stores(&self, system: &mut dyn System) -> bool {
        let mut whole = true;
        let mut wrote = Vec::new();
        let mut stores = self.stores.borrow_mut();
        for (name, (store, changed)) in stores.lasting.iter_mut().filter(|s| s.1.1) {
            let file = format!("{STORE}{name}");
            let text = written(store);
            // One too large to write is not left behind as it was before: half of what a
            // site knows is worse than nothing.
            if store.is_empty() || text.len() > MOST_WRITTEN {
                let gone = system.remove(&self.file(&file));
                *changed = !matches!(gone, Ok(()) | Err(Status::NotFound));
            } else {
                self.make_room(text.len(), &file, system);
                *changed = system.write(&self.file(&file), text.as_bytes()).is_err();
                wrote.push(file);
            }
            whole &= !*changed;
        }
        if !wrote.is_empty() {
            let mut order = self.sites(system);
            order.retain(|(name, _)| !wrote.contains(name));
            let order = order.into_iter().map(|o| o.0).chain(wrote);
            let text: String = order.map(|name| name + "\n").collect();
            // Without it the wrong site may have to go first; no more than that.
            let _ = system.write(&self.file(ORDER), text.as_bytes());
        }
        whole
    }

    /// Takes away what the sites longest away have, until `size` bytes more fit.
    fn make_room(&self, size: usize, but: &str, system: &mut dyn System) {
        let mut sites = self.sites(system);
        sites.retain(|s| s.0 != but);
        let mut all: usize = sites.iter().map(|s| s.1).sum();
        let mut left = sites.len();
        for (name, its) in sites {
            if all + size <= MOST_OF_ALL && left < MOST_SITES {
                break;
            }
            if system.remove(&self.file(&name)).is_ok() {
                all -= its;
                left -= 1;
            }
        }
    }

    /// The files of sites that have something here and how large they are, the one that
    /// has not written for the longest first.
    fn sites(&self, system: &mut dyn System) -> Vec<(String, usize)> {
        let order = system.read(&self.file(ORDER)).unwrap_or_default();
        let order = String::from_utf8_lossy(&order);
        let all = system.list(&self.folder).unwrap_or_default();
        let files = all.into_iter().map(|e| (e.name, e.size as usize));
        let mut files: Vec<_> = files.filter(|f| f.0.starts_with(STORE)).collect();
        files.sort_by_cached_key(|f| order.lines().position(|line| line == f.0));
        files
    }

    /// The app has written in the file at `path` or taken it away: if it is that of the
    /// cookies, all is forgotten.
    pub fn touched(&mut self, path: &str, system: &mut dyn System) {
        if path != self.file(COOKIES) {
            return;
        }
        self.read = true;
        *self.jar.borrow_mut() = Jar::default();
        *self.stores.borrow_mut() = Stores::default();
        let sites = self.sites(system).into_iter().map(|s| s.0);
        for name in sites.chain([ORDER.to_string()]) {
            let _ = system.remove(&self.file(&name));
        }
    }
}

/// What the scripts of one page may ask of it all.
#[derive(Debug)]
struct Page {
    url: Url,
    origin: String,
    jar: Rc<RefCell<Jar>>,
    stores: Rc<RefCell<Stores>>,
}

impl Page {
    fn with<T>(&self, lasts: bool, what: impl FnOnce(&mut Store, &mut bool) -> T) -> T {
        let mut stores = self.stores.borrow_mut();
        let name = self.origin.clone();
        if lasts {
            let (store, changed) = stores.lasting.entry(name).or_default();
            what(store, changed)
        } else {
            what(stores.passing.entry(name).or_default(), &mut false)
        }
    }
}

impl Keeper for Page {
    fn cookies(&self, now: f64) -> String {
        let jar = self.jar.borrow();
        jar.for_scripts(&self.url, (now / 1000.0) as u64)
    }

    fn take_cookie(&self, said: &str, now: f64) {
        let mut jar = self.jar.borrow_mut();
        jar.take(&self.url, said, (now / 1000.0) as u64, true);
    }

    fn stored(&self, lasts: bool) -> Vec<(String, String)> {
        self.with(lasts, |store, _| {
            store.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        })
    }

    fn store(&self, lasts: bool, key: &str, value: Option<&str>) -> bool {
        self.with(lasts, |store, changed| {
            let Some(value) = value else {
                *changed |= store.remove(key).is_some();
                return true;
            };
            if store.get(key).is_some_and(|old| old == value) {
                return true;
            }
            let others = store.iter().filter(|(k, _)| *k != key);
            let used: usize = others.map(|(k, v)| k.len() + v.len()).sum();
            if used + key.len() + value.len() > MOST {
                return false;
            }
            store.insert(key.to_string(), value.to_string());
            *changed = true;
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_is_written_and_read_as_it_was() {
        let mut store = Store::new();
        for (k, v) in [
            ("a", "1"),
            ("", ""),
            ("l\\inje\n", "to\nlinjer\tog \\n"),
            ("æ", "😀\r"),
        ] {
            store.insert(k.to_string(), v.to_string());
        }
        assert_eq!(read(&written(&store)), store);
        assert_eq!(read("x\ny\\"), Store::new());
    }
}
