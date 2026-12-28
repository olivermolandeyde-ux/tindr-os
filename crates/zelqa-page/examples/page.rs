// SPDX-License-Identifier: Apache-2.0
//! Runs a page's scripts on the host: what they say, and the page as they leave it.
//! `page <address> [file with the page] [seconds] > out.html`. What is fetched is kept in
//! the folder `$KEEP`, so that the same page can be looked at again.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::process::Command;
use std::time::Instant;

use zelqa_page::{Answer, Ask, Scripts, Wish};

fn fetch(ask: &Ask) -> Option<Answer> {
    // What cannot be fetched here may stand in the folder `$STAND`, by its address.
    let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    let stand: String = ask.url.chars().map(plain).collect();
    let stand = std::env::var("STAND").map(|dir| format!("{dir}/{stand}"));
    if let Some(body) = stand.ok().and_then(|f| std::fs::read(f).ok()) {
        return Some(Answer {
            status: 200,
            url: ask.url.clone(),
            headers: Vec::new(),
            body,
        });
    }
    let keep = std::env::var("KEEP").unwrap_or_else(|_| "/tmp".into());
    let mut hash = DefaultHasher::new();
    (&ask.method, &ask.url, &ask.body).hash(&mut hash);
    let name = format!("{keep}/{:016x}", hash.finish());
    let (head, body) = (format!("{name}.head"), format!("{name}.body"));
    if !std::path::Path::new(&head).exists() {
        let mut curl = Command::new("curl");
        curl.args(["-sL", "--compressed", "-m", "20", "-D", &head, "-o", &body]);
        curl.args(["-A", "ZELQA/1.0", "-X", &ask.method]);
        for (k, v) in &ask.headers {
            curl.args(["-H", &format!("{k}: {v}")]);
        }
        if !ask.body.is_empty() {
            curl.args(["--data-raw", &String::from_utf8_lossy(&ask.body)]);
        }
        curl.arg(&ask.url).status().ok()?;
    }
    let head = std::fs::read_to_string(&head).ok()?;
    // After those of what sent on, the last is the answer.
    let last = head.trim_end().rsplit("\r\n\r\n").next()?;
    let mut lines = last.lines();
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers = lines.filter_map(|l| l.split_once(':'));
    let headers = headers.map(|(k, v)| (k.to_lowercase(), v.trim().to_string()));
    Some(Answer {
        status,
        url: ask.url.clone(),
        headers: headers.collect(),
        body: std::fs::read(&body).unwrap_or_default(),
    })
}

fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let url = &args[0];
    let ask = |url: &str| Ask {
        number: 0,
        method: "GET".into(),
        url: url.into(),
        headers: Vec::new(),
        body: Vec::new(),
        known: zelqa_page::Known::Nowhere,
    };
    let markup = match args.get(1).filter(|f| !f.is_empty()) {
        Some(file) => std::fs::read_to_string(file).unwrap_or_default(),
        None => fetch(&ask(url)).map_or(String::new(), |a| String::from_utf8_lossy(&a.body).into()),
    };
    let most: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let quiet = std::env::var("QUIET").is_ok();
    let wall = 1_800_000_000_000.0;
    let begun = Instant::now();
    let Some(mut page) = Scripts::new(&markup, url, wall, (1280.0, 720.0)) else {
        eprintln!("the page cannot be read");
        return;
    };
    eprintln!("read in {:?}", begun.elapsed());
    let mut now = wall;
    let mut busy = 0.0;
    loop {
        let mut idle = true;
        while let Some(ask) = page.ask() {
            idle = false;
            let answer = fetch(&ask);
            if !quiet {
                let how = answer.as_ref().map(|a| (a.status, a.body.len()));
                eprintln!("[{:>6.0}] {} {} {how:?}", now - wall, ask.method, ask.url);
            }
            page.take(ask.number, answer, now);
        }
        let begun = Instant::now();
        let did = page.step(now);
        let took = begun.elapsed().as_secs_f64() * 1000.0;
        busy += took;
        if took > 100.0 {
            eprintln!("[{:>6.0}] a step took {took:.0} ms", now - wall);
        }
        for (level, text) in page.said() {
            eprintln!("[{:>6.0}] {level}: {text}", now - wall);
        }
        for wish in page.wishes() {
            eprintln!("[{:>6.0}] wish: {wish:?}", now - wall);
            if let Wish::Scroll(to) = wish {
                page.set_scrolled(to as f32, now);
            }
        }
        if page.is_changed() && std::env::var("PLACES").is_ok() && !did {
            // As if all stood on the page, for those who wait to be seen.
            let mut all = Vec::new();
            if let Some(root) = page.changed() {
                let mut seen = Vec::new();
                root.walk(&mut seen);
                for (n, el) in seen.into_iter().enumerate() {
                    all.push((el.key, [0.0, n as f32, 1000.0, 20.0]));
                }
            }
            let all = zelqa_page::Stands {
                places: all,
                ..Default::default()
            };
            page.set_places(all, 5000.0);
            continue;
        }
        if did {
            now += took;
            continue;
        }
        if idle {
            let due = page.due().max(now);
            if due - wall > most * 1000.0 || !due.is_finite() {
                break;
            }
            now = due + 0.1;
        }
    }
    eprintln!("done at {:.0} ms, {busy:.0} ms of work", now - wall);
    page.write(0, None, None);
    let html = page.changed().or_else(|| page.now());
    if let Some(root) = html {
        for child in &root.children {
            println!("{}", zelqa_browser::html::serialize(child));
        }
    }
}

fn main() {
    let thread = std::thread::Builder::new().stack_size(256 << 20).spawn(run);
    let _ = thread.map(std::thread::JoinHandle::join);
}
