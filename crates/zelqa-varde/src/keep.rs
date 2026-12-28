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

use crate::host::System;

/// The file of cookies, and what the names of those of single sites begin with.
const COOKIES: &str = "kapsler";
const STORE: &str = "lager-";
/// How much one site may keep, in bytes, and how many sites at the most.
const MOST: usize = 5 << 20;
const MOST_SITES: usize = 200;
/// How long after a change it is written, in nanoseconds: several come together.
const SOON: i64 = 1_000_000_000;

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
    changed: Option<i64>,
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

    /// Writes what has changed, a little after it did.
    pub fn save(&mut self, system: &mut dyn System) {
        let cookies = self.jar.borrow().is_changed();
        if !cookies && !self.stores.borrow().lasting.values().any(|s| s.1) {
            self.changed = None;
            return;
        }
        let now = system.monotonic_ns();
        if now - *self.changed.get_or_insert(now) < SOON {
            return;
        }
        self.changed = None;
        // The folder is there from before, or it is made now.
        if system.list(&self.folder).is_err() {
            let above = self.folder.rsplit_once('/').map_or("", |f| f.0);
            if system.list(above).is_err() {
                let _ = system.make_folder(above);
            }
            let _ = system.make_folder(&self.folder);
        }
        if cookies {
            let text = self.jar.borrow_mut().written(seconds(system));
            let _ = system.write(&self.file(COOKIES), text.as_bytes());
        }
        let mut stores = self.stores.borrow_mut();
        for (name, (store, changed)) in &mut stores.lasting {
            if !core::mem::take(changed) {
                continue;
            }
            let path = self.file(&format!("{STORE}{name}"));
            let _ = match store.is_empty() {
                true => system.remove(&path),
                false => system.write(&path, written(store).as_bytes()),
            };
        }
        // There is an end to how many sites have something here.
        let sites = self.sites(system);
        let open = |name: &str| {
            let name = name.strip_prefix(STORE).unwrap_or(name);
            stores.lasting.contains_key(name)
        };
        let more = sites.len().saturating_sub(MOST_SITES);
        for name in sites.iter().filter(|n| !open(n)).take(more) {
            let _ = system.remove(&self.file(name));
        }
    }

    /// The files of sites that have something here.
    fn sites(&self, system: &mut dyn System) -> Vec<String> {
        let all = system.list(&self.folder).unwrap_or_default();
        let names = all.into_iter().map(|e| e.name);
        names.filter(|n| n.starts_with(STORE)).collect()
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
        for name in self.sites(system) {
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
