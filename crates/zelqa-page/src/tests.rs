// SPDX-License-Identifier: Apache-2.0
//! The pages in `testdata/` say the same here as in a grown browser, which made the `.txt`
//! beside each with `testdata/oracle.cjs`.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::{Answer, Ask, Scripts, Wish};

const HOST: &str = "https://side.test";

/// The web as those pages know it: the files beside them, and one place that says what it
/// was asked.
fn web(ask: &Ask) -> Option<Answer> {
    let path = ask.url.strip_prefix(HOST)?;
    let (path, search) = path.split_at(path.find('?').unwrap_or(path.len()));
    let said = |name: &str| {
        let found = ask.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name));
        found.map_or("", |h| &h.1).to_string()
    };
    let text = |v: &str| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""));
    let (status, headers, body) = if path == "/echo" {
        let body = String::from_utf8_lossy(&ask.body);
        let all = [
            &ask.method,
            search,
            &body,
            &said("content-type"),
            &said("x-mine"),
        ]
        .map(text);
        let kind = ("content-type".to_string(), "application/json".to_string());
        let back = ("x-back".to_string(), "yes".to_string());
        (
            201,
            Vec::from([kind, back]),
            format!("[{}]", all.join(",")).into_bytes(),
        )
    } else {
        match std::fs::read(format!("{}/testdata{path}", env!("CARGO_MANIFEST_DIR"))) {
            Ok(body) => (200, Vec::new(), body),
            Err(_) => (404, Vec::new(), b"gone".to_vec()),
        }
    };
    Some(Answer {
        status,
        url: ask.url.clone(),
        headers,
        body,
    })
}

/// Runs a page for a while and gives what it wrote to its console.
fn run(markup: &str, name: &str) -> (Scripts, String) {
    let mut now = 1_798_000_000_000.0;
    let end = now + 700.0;
    let address = format!("{HOST}/{name}");
    let mut page = Scripts::new(markup, &address, now, (1000.0, 600.0)).expect("a page");
    let mut said = String::new();
    while now < end {
        while let Some(ask) = page.ask() {
            let answer = web(&ask);
            page.take(ask.number, answer, now);
        }
        let did = page.step(now);
        for (level, line) in page.said() {
            if level == "error" && std::env::var("SAY").is_ok() {
                std::println!("{line}");
            }
            if level == "log" {
                said += &format!("{line}\n");
            }
        }
        if !did {
            now = (now + 1.0).max(page.due().min(end));
        }
    }
    (page, said)
}

#[track_caller]
fn same(name: &str, markup: &str, want: &str) {
    let said = std::thread::Builder::new().stack_size(8 << 20);
    let (own, markup) = (format!("{name}.html"), markup.to_string());
    let said = said.spawn(move || run(&markup, &own).1).expect("a thread");
    let said = said.join().expect("the page fell");
    // All of it, for whoever wants to see how the two differ.
    if let Ok(to) = std::env::var("DUMP") {
        std::fs::write(to, &said).unwrap();
    }
    for (n, (said, want)) in said.lines().zip(want.lines()).enumerate() {
        assert_eq!(said, want, "line {} of {name}", n + 1);
    }
    assert_eq!(said.lines().count(), want.lines().count());
}

macro_rules! as_in_a_browser {
    ($($name:ident)*) => {$(
        #[test]
        fn $name() {
            same(
                stringify!($name),
                include_str!(concat!("../testdata/", stringify!($name), ".html")),
                include_str!(concat!("../testdata/", stringify!($name), ".txt")),
            );
        }
    )*};
}

as_in_a_browser! { tree events loading net kinds shade reading choices paths xml waits addresses customs countries weekdays frames }

#[test]
fn what_a_script_wants_of_the_app_is_told() {
    let (mut page, _) = run(
        "<p id=p><script>scrollTo(0, 50); location.href = '/der'; p.textContent = 'nå';</script>",
        "her.html",
    );
    let wishes = page.wishes();
    assert!(wishes.contains(&Wish::Scroll(50)), "{wishes:?}");
    assert!(
        wishes.contains(&Wish::Go(format!("{HOST}/der"), false)),
        "{wishes:?}"
    );
    assert!(
        page.changed()
            .is_some_and(|root| root.text_shown().contains("nå"))
    );
    assert!(page.changed().is_none());
}

#[test]
fn a_press_is_told_and_may_be_taken() {
    let (mut page, _) = run(
        "<a id=a href='/x'>x</a><script>let n = 0; a.onclick = e => { e.preventDefault(); a.title = ++n; }</script>",
        "her.html",
    );
    let key = |page: &Scripts| page.now().and_then(|r| r.find_tag("a").map(|a| a.key));
    let key = key(&page).expect("the link");
    page.user(key, "click", &[], 1_798_000_001_000.0);
    assert!(page.wishes().iter().all(|w| !matches!(w, Wish::Go(..))));
    let root = page.now().expect("a page");
    assert_eq!(root.find_tag("a").and_then(|a| a.attr("title")), Some("1"));
}
