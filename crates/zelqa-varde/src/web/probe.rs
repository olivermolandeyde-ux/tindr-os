// SPDX-License-Identifier: Apache-2.0
//! One web page by itself, with no app or system round it: what the official tests of the
//! web are run in (see `docs/nett-plan.md`). Its clock goes only when there is nothing to
//! do, so that waiting takes no time.

use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use zelqa_browser::render::paint_at;
use zelqa_gfx::Canvas;

use super::{Page, PxRect, paper};
use zelqa_page::{Answer, Ask};

#[derive(Debug)]
pub struct Probe {
    page: Rc<Page>,
    size: (i32, i32),
    now: f64,
}

/// What the web answers a page: its status, headers and body.
pub type Fetched = Option<(u16, Vec<(String, String)>, Vec<u8>)>;

impl Probe {
    pub fn new(content: &str, address: &str, size: (i32, i32)) -> Self {
        let now = 1_798_000_000_000.0;
        let page = Page::live(content, address, now, None);
        page.wide.set(size.0);
        page.view.set(size.1);
        page.probed.set(true);
        Probe {
            page: Rc::new(page),
            size,
            now,
        }
    }

    /// Goes on until there is nothing more to do, `most` milliseconds have gone by for the
    /// page, or `done` says so of a line it has written to its console.
    pub fn run(
        &mut self,
        most: f64,
        fetch: &mut dyn FnMut(&Ask) -> Fetched,
        done: &mut dyn FnMut(&str, &str) -> bool,
    ) {
        let end = self.now + most;
        let page = self.page.clone();
        // One that never comes to rest is left.
        for _ in 0..20_000 {
            let mut busy = false;
            while let Some((which, url)) = page.wants() {
                let came = file(fetch, url);
                page.take_style(
                    which,
                    came.map(|a| String::from_utf8_lossy(&a).into_owned()),
                );
                busy = true;
            }
            if busy {
                page.show_now();
            }
            page.laid(self.size.0);
            while let Some((name, url)) = page.wants_font() {
                busy |= page.take_font(&name, file(fetch, url).as_deref());
            }
            while let Some((source, url)) = page.wants_picture() {
                let file = match url {
                    Some(url) => file(fetch, url),
                    None => zelqa_browser::web::letters::inside(&source),
                };
                busy |= page.take_picture(&source, file.as_deref());
            }
            if busy {
                page.show_now();
            }
            busy |= page.work(self.now);
            while let Some(ask) = page.wants_answer() {
                let answer = fetch(&ask).map(|(status, headers, body)| Answer {
                    status,
                    url: ask.url.clone(),
                    headers,
                    body,
                });
                page.take_answer(ask.number, answer, self.now);
                busy = true;
            }
            let lines = match &mut *page.scripts.borrow_mut() {
                Some(scripts) => scripts.said(),
                None => Vec::new(),
            };
            if lines.iter().any(|(level, line)| done(level, line)) {
                return;
            }
            page.wishes();
            if page.is_changed() {
                page.renew();
                busy = true;
            }
            if !busy {
                let due = page.work_due();
                if due > end {
                    return;
                }
                self.now = self.now.max(due) + 1.0;
            }
        }
    }

    pub fn draw(&self, c: &mut Canvas<'_>) {
        let (w, h) = self.size;
        let laid = self.page.laid(w);
        let behind = self.page.behind(w).unwrap_or(paper().surface);
        let clip = PxRect::new(0, 0, w, h);
        paint_at(c, &laid, paper(), behind, ((0, 0), 1), clip, |_| None);
    }
}

/// The file at an address, when there is one.
fn file(fetch: &mut dyn FnMut(&Ask) -> Fetched, url: String) -> Option<Vec<u8>> {
    let ask = Ask {
        number: 0,
        method: "GET".to_string(),
        url,
        headers: Vec::new(),
        body: Vec::new(),
        known: zelqa_page::Known::Nowhere,
    };
    fetch(&ask).filter(|a| a.0 == 200).map(|a| a.2)
}
