// SPDX-License-Identifier: Apache-2.0
//! Reading the chosen sites, politely: only pages of those sites, only what their
//! `robots.txt` allows, one request at a time and with a pause between two to a site.

use crate::icon;
use crate::index::{Document, Index};
use crate::net::Web;
use crate::robots::Rules;
use crate::text;
use std::collections::{HashSet, VecDeque};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use zelqa_fetch::Url;

/// The name `robots.txt` may address Surfy by.
pub const NAME: &str = "surfy";
/// The longest pause a site is given, whatever it asks for.
const MOST_DELAY: u64 = 30;
/// The most addresses waiting for one site.
const MOST_WAITING: usize = 20_000;
/// The longest address that is kept: they are held in memory by the thousand.
const MOST_ADDRESS: usize = 2048;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub pages_per_site: usize,
    pub delay: Duration,
    /// What has been kept is handed over each time this many more pages are.
    pub publish_every: usize,
    /// Only for tests: sites on this machine.
    pub local: bool,
}

struct Site {
    host: String,
    rules: Rules,
    waiting: VecDeque<String>,
    seen: HashSet<String>,
    kept: usize,
    asked: usize,
    next: Instant,
    delay: Duration,
}

fn host_of(url: &Url) -> String {
    format!("{}:{}", url.host, url.port)
}

impl Site {
    /// Takes in an address if it is of this site, allowed and new.
    fn offer(&mut self, address: &str) {
        let Some(url) = Url::parse(address) else {
            return;
        };
        let address = url.text();
        if address.len() <= MOST_ADDRESS
            && host_of(&url) == self.host
            && self.rules.allows(&url.path)
            && self.waiting.len() < MOST_WAITING
            && self.seen.insert(address.clone())
        {
            self.waiting.push_back(address);
        }
    }
}

/// The rules of the site at `start`: none when it has no `robots.txt`, and nothing at all
/// allowed when it could not be asked.
fn rules_of(web: &mut Web, start: &Url) -> Rules {
    let Some(address) = start.join("/robots.txt") else {
        return Rules::nothing();
    };
    match web.get(&address.text()) {
        Ok(page) if page.response.status == 200 => {
            Rules::parse(&text::decode(&page.response.body), NAME)
        }
        Ok(page) if (400..500).contains(&page.response.status) => Rules::default(),
        _ => Rules::nothing(),
    }
}

/// Sites read at the same time. Each is still asked for one page at a time, with its
/// pause between them: only different sites are asked together.
const AT_ONCE: usize = 8;

/// What the reading of a site has to tell.
enum News {
    Said(String),
    Page(Document),
    /// The name of a site and its little picture.
    Icon(String, Vec<u8>),
}

/// The site beginning at `url`, ready to be read.
fn site_of(web: &mut Web, url: &Url, limits: Limits, said: &mut dyn FnMut(String)) -> Site {
    let rules = rules_of(web, url);
    let delay = rules.delay.map_or(limits.delay, |s| {
        Duration::from_secs(s.min(MOST_DELAY)).max(limits.delay)
    });
    let mut site = Site {
        host: host_of(url),
        rules,
        waiting: VecDeque::new(),
        seen: HashSet::new(),
        kept: 0,
        asked: 0,
        next: Instant::now() + delay,
        delay,
    };
    site.offer(&url.text());
    if site.waiting.is_empty() {
        said(format!("{}: may not be read", url.text()));
    }
    site
}

/// The most addresses asked for a site's picture.
const MOST_ICONS_TRIED: usize = 3;

/// The little picture of the site `page` is of: what the page points to, or else the
/// file every site used to have. Asked with the same pause between as for pages.
fn icon_of(web: &mut Web, site: &mut Site, page: &Url, said: &[String]) -> Option<Vec<u8>> {
    let usual = page.join("/favicon.ico").map(|u| u.text());
    let tried = said.iter().take(MOST_ICONS_TRIED - 1).cloned().chain(usual);
    for address in tried {
        let Some(url) = Url::parse(&address) else {
            continue;
        };
        // Only from the site itself, under its rules and with its pauses: a page does not
        // get to send the reading anywhere it likes.
        if host_of(&url) != site.host || !site.rules.allows(&url.path) {
            continue;
        }
        std::thread::sleep(site.next.saturating_duration_since(Instant::now()));
        let answer = web.get(&address);
        site.next = Instant::now() + site.delay;
        // Sent elsewhere, it is as if it had pointed elsewhere.
        if let Ok(found) = answer
            && host_of(&found.address) == site.host
            && site.rules.allows(&found.address.path)
            && found.response.status == 200
            && let Some(png) = icon::png_of(&found.response.body)
        {
            return Some(png);
        }
    }
    None
}

/// Reads one site to its end, telling `news` what is found on the way.
fn read_site(url: &Url, limits: Limits, news: &mut dyn FnMut(News)) {
    let mut web = Web::new(limits.local);
    let mut site = site_of(&mut web, url, limits, &mut |line| news(News::Said(line)));
    let mut kept = HashSet::new();
    let mut pictured = false;
    // A site that answers badly is not asked for ever.
    while site.kept < limits.pages_per_site && site.asked < limits.pages_per_site * 2 {
        let Some(address) = site.waiting.pop_front() else {
            return;
        };
        std::thread::sleep(site.next.saturating_duration_since(Instant::now()));
        site.asked += 1;
        let answer = web.get(&address);
        site.next = Instant::now() + site.delay;
        let page = match answer {
            Ok(page) if page.response.status == 200 => page,
            Ok(page) => {
                news(News::Said(format!("{address}: {}", page.response.status)));
                continue;
            }
            Err(why) => {
                news(News::Said(format!("{address}: {why:?}")));
                continue;
            }
        };
        // Sent elsewhere: kept only if the place it came from is of this site and allowed.
        let from = page.address;
        if host_of(&from) != site.host || !site.rules.allows(&from.path) {
            continue;
        }
        let kind = page
            .response
            .headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("content-type"))
            .map_or(String::new(), |h| h.1.to_ascii_lowercase());
        if !kind.is_empty() && !kind.contains("html") {
            continue;
        }
        let read = text::read(&text::decode(&page.response.body), &from);
        for link in &read.links {
            site.offer(link);
        }
        site.seen.insert(from.text());
        // Once for a site, from the first page of it that is read.
        if !std::mem::replace(&mut pictured, true)
            && let Some(png) = icon_of(&mut web, &mut site, &from, &read.icons)
        {
            news(News::Icon(from.host.clone(), png));
        }
        if !read.hidden && !read.text.is_empty() && kept.insert(from.text()) {
            site.kept += 1;
            news(News::Page(Document {
                url: from.text(),
                title: read.title,
                text: read.text,
            }));
        }
    }
}

/// Reads the sites beginning at `starts` and gives what was found. `said` hears what
/// happens, a line at a time, and `so_far` gets what is kept while the reading goes on.
pub fn crawl(
    starts: &[String],
    limits: Limits,
    said: &mut dyn FnMut(&str),
    so_far: &mut dyn FnMut(&Index),
) -> Index {
    // One start to a site: two readers of the same site would ask it twice as often.
    let mut hosts = HashSet::new();
    let mut waiting = VecDeque::new();
    for start in starts {
        let Some(url) = Url::parse(start) else {
            said(&format!("not an address: {start}"));
            continue;
        };
        if hosts.insert(host_of(&url)) {
            waiting.push_back(url);
        }
    }
    let readers = AT_ONCE.min(waiting.len());
    let waiting = Mutex::new(waiting);
    let mut index = Index::default();
    std::thread::scope(|scope| {
        let (tell, hear) = mpsc::channel();
        for _ in 0..readers {
            let (tell, waiting) = (tell.clone(), &waiting);
            scope.spawn(move || {
                loop {
                    let next = waiting.lock().ok().and_then(|mut w| w.pop_front());
                    let Some(url) = next else {
                        return;
                    };
                    read_site(&url, limits, &mut |news| {
                        // Nobody listens only when the whole reading is given up.
                        let _ = tell.send(news);
                    });
                }
            });
        }
        drop(tell);
        let mut kept = HashSet::new();
        for news in hear {
            match news {
                News::Said(line) => said(&line),
                News::Icon(host, png) => index.set_icon(&host, png),
                News::Page(page) => {
                    if !kept.insert(page.url.clone()) {
                        continue;
                    }
                    index.add(page);
                    if index.len() % limits.publish_every.max(1) == 0 {
                        said(&format!("{} pages kept", index.len()));
                        so_far(&index);
                    }
                }
            }
        }
    });
    index
}
