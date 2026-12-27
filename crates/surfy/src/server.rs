// SPDX-License-Identifier: Apache-2.0
//! The search page: plain HTML with no scripts, over HTTP.

use crate::index::{Hit, Index};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const MOST_REQUEST: usize = 8192;
const MOST_QUESTION: usize = 200;
const MOST_HITS: usize = 20;
/// The most questions answered at once; others are turned away.
const MOST_AT_ONCE: usize = 32;
/// How long a caller has to say all of their question.
const PATIENCE: Duration = Duration::from_secs(5);

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `%41` as the byte it stands for, and `+` as a space.
pub fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => match (bytes.get(i + 1), bytes.get(i + 2)) {
                (Some(&a), Some(&b)) if hex(a).is_some() && hex(b).is_some() => {
                    out.push((hex(a).unwrap_or(0) * 16 + hex(b).unwrap_or(0)) as u8);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// How the pages look: one calm column, in the colours of ZELQA, light or dark as the
/// reader has it.
const STYLE: &str = "\
body{font-family:sans-serif;margin:0;background:#f3f5f4;color:#0f181c;line-height:1.5}\
main{max-width:640px;margin:0 auto;padding:24px 20px 40px}\
.brand{font-size:28px;font-weight:700;margin:0 0 4px}\
.asked{color:#4e5f66;margin:0 0 20px}\
.hit{background:#fff;border:1px solid #e1e5e4;border-radius:12px;padding:14px 18px;margin:0 0 12px}\
.where{color:#4e5f66;font-size:13px;margin:0 0 2px}\
h2{font-size:18px;line-height:1.3;margin:0 0 6px}\
a{color:#1a56b0;text-decoration:none}\
a:hover{text-decoration:underline}\
.about{margin:0;color:#26343f;font-size:15px}\
.foot{color:#4e5f66;font-size:13px;margin:24px 0 0}\
@media (prefers-color-scheme:dark){\
body{background:#0b1216;color:#e8eef1}\
.hit{background:#14181d;border-color:#262d34}\
.asked,.where,.foot{color:#9ba6b1}\
.about{color:#c6d2dc}\
a{color:#7db4ff}}";

/// Where a page is, as a reader takes it in: the site, and then the way down it.
fn place(url: &str) -> String {
    let bare = url.split_once("://").map_or(url, |(_, rest)| rest);
    let bare = bare.split(['?', '#']).next().unwrap_or(bare);
    let mut parts = bare.split('/').filter(|p| !p.is_empty());
    let site = parts.next().unwrap_or("");
    let mut out = site.strip_prefix("www.").unwrap_or(site).to_string();
    for part in parts.take(3) {
        out.push_str(" › ");
        let part = unescaped(&part.replace('+', "%2B"));
        let part = part.replace(['-', '_'], " ");
        match part.chars().count() > 32 {
            true => {
                out.extend(part.chars().take(31));
                out.push('…');
            }
            false => out.push_str(&part),
        }
    }
    out
}

/// The page for a question, or the front page for none.
pub fn page(question: &str, hits: &[Hit], pages: usize) -> String {
    let asked = escaped(question);
    let mut body = String::from("<main><h1 class=\"brand\">Surfy</h1>");
    if question.is_empty() {
        body.push_str("<p class=\"asked\">Skriv det du vil finne i adressefeltet.</p>");
    } else {
        body.push_str(&format!("<p class=\"asked\">Treff for «{asked}»</p>"));
        if hits.is_empty() {
            body.push_str("<p>Ingen treff. Prøv andre ord.</p>");
        }
    }
    for hit in hits {
        body.push_str(&format!(
            "<div class=\"hit\"><p class=\"where\">{place}</p>\
             <h2><a href=\"{url}\">{title}</a></h2><p class=\"about\">{snippet}</p></div>",
            place = escaped(&place(&hit.url)),
            url = escaped(&hit.url),
            title = escaped(&hit.title),
            snippet = escaped(&hit.snippet),
        ));
    }
    body.push_str(&format!(
        "<p class=\"foot\">Surfy søker i {pages} sider fra utvalgte nettsteder.</p></main>"
    ));
    format!(
        "<!doctype html><html lang=\"nb\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">\
         <title>{}Surfy</title><style>{STYLE}</style></head><body>{body}</body></html>",
        match question {
            "" => String::new(),
            _ => format!("{asked} – "),
        }
    )
}

/// The status line's end and the page for the first line of a request.
fn answer(request: &str, index: &Index) -> (&'static str, String) {
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "GET" && method != "HEAD" {
        return ("405 Method Not Allowed", page("", &[], index.len()));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/" {
        return ("404 Not Found", page("", &[], index.len()));
    }
    let question = query
        .split('&')
        .find_map(|p| p.strip_prefix("q="))
        .map(unescaped)
        .unwrap_or_default();
    let question: String = question
        .chars()
        .filter(|c| !c.is_control())
        .take(MOST_QUESTION)
        .collect();
    let question = question.trim();
    let hits = index.search(question, MOST_HITS);
    ("200 OK", page(question, &hits, index.len()))
}

fn talk(mut stream: TcpStream, index: &RwLock<Index>) -> std::io::Result<()> {
    stream.set_write_timeout(Some(PATIENCE))?;
    let started = Instant::now();
    let mut got = Vec::new();
    let mut buf = [0u8; 1024];
    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
        // One limit for the whole request, so that a slow caller cannot hold on.
        let left = PATIENCE.saturating_sub(started.elapsed());
        if left.is_zero() || got.len() > MOST_REQUEST {
            return Ok(());
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut buf)? {
            0 => return Ok(()),
            n => got.extend_from_slice(&buf[..n]),
        }
    }
    let request = String::from_utf8_lossy(&got);
    let first = request.lines().next().unwrap_or("");
    let (status, html) = {
        let index = index.read().unwrap_or_else(|e| e.into_inner());
        answer(first, &index)
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\r\n",
        html.len()
    );
    stream.write_all(head.as_bytes())?;
    if !first.starts_with("HEAD ") {
        stream.write_all(html.as_bytes())?;
    }
    Ok(())
}

/// Answers every caller of `listener`, each on a thread of its own.
pub fn serve(listener: TcpListener, index: Arc<RwLock<Index>>) {
    let busy = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            // As when there are no more files to be had: wait a little.
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if busy.fetch_add(1, Ordering::SeqCst) >= MOST_AT_ONCE {
            busy.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (index, done) = (index.clone(), busy.clone());
        let started = std::thread::Builder::new().spawn(move || {
            // A caller that goes away is no fault of ours.
            let _ = talk(stream, &index);
            done.fetch_sub(1, Ordering::SeqCst);
        });
        if started.is_err() {
            busy.fetch_sub(1, Ordering::SeqCst);
        }
    }
}
