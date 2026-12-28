// SPDX-License-Identifier: Apache-2.0
//! What sites ask to have remembered (cookies, RFC 6265 and what browsers have agreed on
//! since). Only the site one is on may keep any or get them back: what a page brings in
//! from others can follow nobody from site to site.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::Url;

/// The most each site and all together may keep, and how large one may be.
const MOST_OF_A_SITE: usize = 180;
const MOST: usize = 3000;
const LARGEST: usize = 4096;
/// The longest one is kept: 400 days.
const LONGEST: u64 = 400 * 86_400;

/// When one is sent to its site from others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Follows {
    /// Never.
    Not,
    /// When one is led there by a link.
    Links,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cookie {
    name: String,
    value: String,
    host: String,
    /// Also for the hosts under it.
    under: bool,
    path: String,
    secure: bool,
    /// Scripts are not told of it.
    hidden: bool,
    follows: Follows,
    /// Seconds since 1970; those without end with the program.
    ends: Option<u64>,
    /// What number it was given: those that came first are said first.
    born: u64,
}

impl Cookie {
    fn is_for(&self, url: &Url, now: u64) -> bool {
        let host = self.host == url.host || (self.under && is_under(&url.host, &self.host));
        host && self.ends.is_none_or(|e| e > now)
            && (url.secure || !self.secure)
            && on_path(&url.path, &self.path)
    }

    fn is(&self, other: &Cookie) -> bool {
        self.name == other.name && self.host == other.host && self.path == other.path
    }
}

fn is_under(host: &str, above: &str) -> bool {
    !is_number(host)
        && host
            .strip_suffix(above)
            .is_some_and(|rest| rest.ends_with('.'))
}

/// Whether a host is an address of numbers and not a name.
fn is_number(host: &str) -> bool {
    host.rsplit('.')
        .next()
        .is_some_and(|last| last.bytes().all(|b| b.is_ascii_digit()))
}

fn on_path(path: &str, own: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or("/");
    path.strip_prefix(own)
        .is_some_and(|rest| rest.is_empty() || own.ends_with('/') || rest.starts_with('/'))
}

/// Names under which others give out names: `Domain` may not be one of these. The large
/// ones, and those that are the same way in many countries.
const SHARED: [&str; 44] = [
    "github.io",
    "gitlab.io",
    "pages.dev",
    "workers.dev",
    "r2.dev",
    "vercel.app",
    "now.sh",
    "netlify.app",
    "web.app",
    "firebaseapp.com",
    "herokuapp.com",
    "azurewebsites.net",
    "azurestaticapps.net",
    "cloudapp.net",
    "cloudfront.net",
    "amazonaws.com",
    "elasticbeanstalk.com",
    "blogspot.com",
    "appspot.com",
    "run.app",
    "onrender.com",
    "fly.dev",
    "glitch.me",
    "repl.co",
    "replit.app",
    "replit.dev",
    "ngrok.io",
    "ngrok.app",
    "surge.sh",
    "myshopify.com",
    "lovable.app",
    "trycloudflare.com",
    "translate.goog",
    "githubusercontent.com",
    "kommune.no",
    "stat.no",
    "dep.no",
    "priv.no",
    "mil.no",
    "vgs.no",
    "fhs.no",
    "idrett.no",
    "museum.no",
    "folkebibl.no",
];
const IN_COUNTRIES: [&str; 18] = [
    "co", "com", "org", "net", "gov", "edu", "ac", "or", "ne", "go", "gob", "gouv", "mil", "nom",
    "info", "sch", "ltd", "id",
];

/// How many of the last parts of a name are given out by others.
fn shared_parts(host: &str) -> usize {
    let mut last = host.rsplit('.');
    let (Some(top), Some(next)) = (last.next(), last.next()) else {
        return 1;
    };
    let two = &host[host.len() - top.len() - next.len() - 1..];
    if SHARED.contains(&two) || (top.len() == 2 && IN_COUNTRIES.contains(&next)) {
        2
    } else {
        1
    }
}

/// The site a host is a part of: what one owner has.
pub fn site_of(host: &str) -> &str {
    if is_number(host) {
        return host;
    }
    let parts = shared_parts(host) + 1;
    match host.rmatch_indices('.').nth(parts - 1) {
        Some((at, _)) => &host[at + 1..],
        None => host,
    }
}

pub fn same_site(a: &Url, b: &Url) -> bool {
    site_of(&a.host) == site_of(&b.host)
}

pub fn same_origin(a: &Url, b: &Url) -> bool {
    (a.secure, &a.host, a.port) == (b.secure, &b.host, b.port)
}

/// All that is remembered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Jar {
    all: Vec<Cookie>,
    given: u64,
    /// Something that is to be kept has changed since [`Jar::written`].
    changed: bool,
}

impl Jar {
    /// Takes one as a server at `url` says it, or as a script there does.
    pub fn take(&mut self, url: &Url, said: &str, now: u64, by_script: bool) {
        let Some(mut new) = read(url, said, now) else {
            return;
        };
        if by_script && new.hidden {
            return;
        }
        let before = self.all.iter().position(|c| c.is(&new));
        // What a script may not see it may not put another in place of, and what is only
        // for safe connections is not changed over one that is not.
        let held = |c: &Cookie| (by_script && c.hidden) || (!url.secure && c.secure);
        if before.is_some_and(|at| held(&self.all[at])) {
            return;
        }
        self.given += 1;
        new.born = self.given;
        if let Some(at) = before {
            let old = self.all.remove(at);
            new.born = old.born;
            self.changed |= old.ends.is_some();
        }
        if new.ends.is_some_and(|e| e <= now) {
            return;
        }
        self.changed |= new.ends.is_some();
        self.all.push(new);
        self.make_room(url, now);
    }

    fn make_room(&mut self, url: &Url, now: u64) {
        self.all.retain(|c| c.ends.is_none_or(|e| e > now));
        let site = site_of(&url.host);
        let own = self.all.iter().filter(|c| site_of(&c.host) == site).count();
        // The one that has been here the longest goes.
        let mut drop_first = |of: &dyn Fn(&Cookie) -> bool| {
            let oldest = self.all.iter().enumerate().filter(|(_, c)| of(c));
            if let Some((at, _)) = oldest.min_by_key(|(_, c)| c.born) {
                self.all.remove(at);
            }
        };
        if own > MOST_OF_A_SITE {
            drop_first(&|c| site_of(&c.host) == site);
        }
        if self.all.len() > MOST {
            let mut oldest = self.all.iter().enumerate();
            let at = oldest.by_ref().min_by_key(|(_, c)| c.born).map(|c| c.0);
            if let Some(at) = at {
                self.all.remove(at);
            }
        }
    }

    fn said(&self, url: &Url, now: u64, which: &dyn Fn(&Cookie) -> bool) -> Option<String> {
        let mut own: Vec<&Cookie> = (self.all.iter())
            .filter(|c| c.is_for(url, now) && which(c))
            .collect();
        own.sort_by_key(|c| (usize::MAX - c.path.len(), c.born));
        let each: Vec<String> = (own.iter())
            .map(|c| match c.name.is_empty() {
                true => c.value.clone(),
                false => format!("{}={}", c.name, c.value),
            })
            .collect();
        (!each.is_empty()).then(|| each.join("; "))
    }

    /// What the scripts of a page are told.
    pub fn for_scripts(&self, url: &Url, now: u64) -> String {
        self.said(url, now, &|c| !c.hidden).unwrap_or_default()
    }

    pub fn is_changed(&self) -> bool {
        self.changed
    }

    /// What was written did not get where it should: it is to be written again.
    pub fn mark_changed(&mut self) {
        self.changed = true;
    }

    /// Forgets all there is.
    pub fn clear(&mut self) {
        self.all.clear();
        self.changed = true;
    }

    /// Those that are to be kept when the program ends, a line for each.
    pub fn written(&mut self, now: u64) -> String {
        self.changed = false;
        let mut out = String::new();
        for c in &self.all {
            let Some(ends) = c.ends.filter(|e| *e > now) else {
                continue;
            };
            let follows = match c.follows {
                Follows::Not => 0,
                Follows::Links => 1,
                Follows::Always => 2,
            };
            let flags = u8::from(c.under) | u8::from(c.secure) << 1 | u8::from(c.hidden) << 2;
            out.push_str(&format!(
                "{}\t{}\t{flags}{follows}\t{ends}\t{}\t{}\n",
                c.host, c.path, c.name, c.value
            ));
        }
        out
    }

    /// Reads what [`Jar::written`] gave.
    pub fn read(text: &str, now: u64) -> Self {
        let mut jar = Jar::default();
        for line in text.lines().take(MOST) {
            let parts: Vec<&str> = line.splitn(6, '\t').collect();
            let [host, path, how, ends, name, value] = parts[..] else {
                continue;
            };
            let how = how.as_bytes();
            let (Ok(ends), [flags, follows]) = (ends.parse::<u64>(), how) else {
                continue;
            };
            if ends <= now || !path.starts_with('/') || host.is_empty() {
                continue;
            }
            jar.given += 1;
            jar.all.push(Cookie {
                name: name.to_string(),
                value: value.to_string(),
                host: host.to_string(),
                under: flags & 1 != 0,
                path: path.to_string(),
                secure: flags & 2 != 0,
                hidden: flags & 4 != 0,
                follows: match follows {
                    b'0' => Follows::Not,
                    b'2' => Follows::Always,
                    _ => Follows::Links,
                },
                ends: Some(ends.min(now + LONGEST)),
                born: jar.given,
            });
        }
        jar
    }
}

/// One as it is said, with what it says left out filled in. `None` when it may not be.
fn read(url: &Url, said: &str, now: u64) -> Option<Cookie> {
    if said.bytes().any(|b| (b < 32 && b != 9) || b == 127) {
        return None;
    }
    let mut parts = said.split(';');
    let pair = parts.next()?;
    let (name, value) = pair.split_once('=').unwrap_or(("", pair));
    let (name, value) = (name.trim(), value.trim());
    if (name.is_empty() && value.is_empty()) || name.len() + value.len() > LARGEST {
        return None;
    }
    let above = url.path.split(['?', '#']).next().unwrap_or("/");
    let above = above.rsplit_once('/').map_or("", |p| p.0);
    let mut new = Cookie {
        name: name.to_string(),
        value: value.replace('\t', " "),
        host: url.host.clone(),
        under: false,
        path: if above.is_empty() { "/" } else { above }.to_string(),
        secure: false,
        hidden: false,
        follows: Follows::Links,
        ends: None,
        born: 0,
    };
    let (mut lasts, mut root) = (false, false);
    for part in parts {
        let (what, how) = part.split_once('=').unwrap_or((part, ""));
        let (what, how) = (what.trim(), how.trim());
        if how.len() > 1024 {
            continue;
        }
        match what.to_ascii_lowercase().as_str() {
            "secure" => new.secure = true,
            "httponly" => new.hidden = true,
            "path" => {
                root = how == "/";
                if how.starts_with('/') {
                    new.path = how.replace('\t', "%09");
                }
            }
            "domain" => {
                let host = how.strip_prefix('.').unwrap_or(how).to_ascii_lowercase();
                (new.under, new.host) = match host.as_str() {
                    "" => (false, url.host.clone()),
                    own if own == url.host && (is_number(own) || site_of(own) == own) => {
                        // A name that others have names under is only for itself.
                        let shared = own.split('.').count() <= shared_parts(own);
                        (!shared && !is_number(own), host)
                    }
                    own if own == url.host || is_under(&url.host, own) => {
                        if own.split('.').count() <= shared_parts(own) {
                            return None;
                        }
                        (true, host)
                    }
                    _ => return None,
                };
            }
            "max-age" => {
                let Ok(for_) = how.parse::<i64>() else {
                    continue;
                };
                lasts = true;
                new.ends = Some(match u64::try_from(for_) {
                    Ok(for_) => now + for_.min(LONGEST),
                    Err(_) => 0,
                });
            }
            "expires" if !lasts => {
                if let Some(at) = moment(how) {
                    new.ends = Some(at.min(now + LONGEST));
                }
            }
            "samesite" => {
                new.follows = match how.to_ascii_lowercase().as_str() {
                    "strict" => Follows::Not,
                    "none" => Follows::Always,
                    _ => Follows::Links,
                }
            }
            _ => {}
        }
    }
    let begins = |with: &str| {
        let head = name.get(..with.len());
        head.is_some_and(|h| h.eq_ignore_ascii_case(with))
    };
    let whole = !begins("__Host-") || (new.secure && !new.under && root);
    let fits = (!new.secure || url.secure)
        && (new.secure || new.follows != Follows::Always)
        && (new.secure || !begins("__Secure-"))
        && whole;
    fits.then_some(new)
}

/// The time a server says, in any of the ways they do, in seconds since 1970.
fn moment(said: &str) -> Option<u64> {
    let (mut clock, mut day, mut month, mut year) = (None, None, None, None);
    let divides = |c: char| !(c.is_ascii_alphanumeric() || c == ':');
    for word in said.split(divides).filter(|w| !w.is_empty()) {
        let digits = word.bytes().take_while(u8::is_ascii_digit).count();
        if clock.is_none() && word.contains(':') {
            let mut each = word.split(':').map(str::parse::<u64>);
            let mut one = || each.next()?.ok();
            clock = Some((one()?, one()?, one()?));
        } else if day.is_none() && (1..=2).contains(&digits) {
            day = word[..digits].parse::<u64>().ok();
        } else if month.is_none() && digits == 0 && word.len() >= 3 {
            const NAMES: &str = "janfebmaraprmayjunjulaugsepoctnovdec";
            let head = word.get(..3)?.to_ascii_lowercase();
            month = NAMES.find(&head).filter(|at| at % 3 == 0);
            month = month.map(|at| at / 3 + 1);
        } else if year.is_none() && (2..=4).contains(&digits) {
            year = word[..digits].parse::<u64>().ok().map(|y| match y {
                0..=69 => y + 2000,
                70..=99 => y + 1900,
                _ => y,
            });
        }
    }
    let ((h, m, s), day, month, year) = (clock?, day?, month? as u64, year?);
    if h > 23 || m > 59 || s > 59 || !(1..=31).contains(&day) || year < 1601 {
        return None;
    }
    if year < 1970 {
        return Some(0);
    }
    // Days since 1970, with years that begin in March.
    let (y, m2) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (153 * m2 + 2) / 5 + day - 1;
    Some((days - 719_468) * 86_400 + h * 3600 + m * 60 + s)
}

/// How a part of a page is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum With {
    /// As one nobody knows.
    None,
    /// Known only where the page itself is from.
    #[default]
    Own,
    /// Known on all of the page's site.
    Site,
}

/// Who asks for something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asker {
    /// The reader goes to a page, from the one said or from none.
    Reader(Option<Url>),
    /// A page brings in a part of itself.
    Page(Url, With),
}

/// What goes along with a fetch, and what is remembered of its answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookies {
    pub jar: Rc<RefCell<Jar>>,
    pub asker: Asker,
}

impl Cookies {
    /// Whether anything is told and taken there at all.
    fn known(&self, url: &Url) -> bool {
        match &self.asker {
            Asker::Reader(_) => true,
            Asker::Page(_, With::None) => false,
            Asker::Page(page, With::Own) => same_origin(page, url),
            Asker::Page(page, With::Site) => same_site(page, url),
        }
    }

    /// What to say to a server when it is asked.
    pub fn header(&self, url: &Url, method: &str, now: u64) -> Option<String> {
        if !self.known(url) {
            return None;
        }
        let least = match &self.asker {
            Asker::Reader(Some(from)) if !same_site(from, url) => match method {
                "GET" | "HEAD" => Follows::Links,
                _ => Follows::Always,
            },
            _ => Follows::Not,
        };
        let goes = |c: &Cookie| match least {
            Follows::Not => true,
            Follows::Links => c.follows != Follows::Not,
            Follows::Always => c.follows == Follows::Always,
        };
        self.jar.borrow().said(url, now, &goes)
    }

    /// Takes in what a server wants remembered.
    pub fn take(&self, url: &Url, headers: &[(String, String)], now: u64) {
        if !self.known(url) {
            return;
        }
        let said = headers
            .iter()
            .filter(|h| h.0.eq_ignore_ascii_case("set-cookie"));
        for (_, said) in said {
            self.jar.borrow_mut().take(url, said, now, false);
        }
    }
}
