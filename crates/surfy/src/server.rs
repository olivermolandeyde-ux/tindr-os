// SPDX-License-Identifier: Apache-2.0
//! The search page: plain HTML with no scripts, over HTTP.

use crate::index::{Hit, Index, words_of};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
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

/// How the pages look: ZELQA's own night, a field to search in, and the hits one after
/// another with room between them. No scripts and nothing fetched from elsewhere.
const STYLE: &str = "\
*{box-sizing:border-box}\
body{font-family:sans-serif;margin:0;background:#0b1216;color:#e8eef1;line-height:1.55}\
.front{max-width:620px;margin:0 auto;padding:96px 20px 40px;text-align:center}\
.planet{display:block;margin:0 auto 12px}\
.front .brand{font-size:64px;font-weight:700;letter-spacing:-1px;margin:0 0 24px;color:#f1f6fa}\
.top{border-bottom:1px solid #1d2228;background:#10171d}\
.top .in{max-width:720px;margin:0 auto;padding:16px 20px;display:flex;flex-wrap:wrap;align-items:center;gap:12px 20px}\
.top .brand{font-size:24px;font-weight:700;color:#f1f6fa;margin:0}\
.top form{flex:1 1 260px;min-width:0;margin:0}\
form .field{display:flex;min-width:0;gap:8px;background:#14181d;border:1px solid #2b343c;border-radius:28px;padding:6px 6px 6px 20px}\
.field:focus-within{border-color:#8cc2ff}\
input{flex:1;min-width:0;border:0;outline:0;background:transparent;color:#e8eef1;font-family:sans-serif;font-size:16px}\
button{border:0;border-radius:22px;background:#c6d2dc;color:#0f151b;font-weight:700;font-size:15px;padding:9px 22px}\
.results{max-width:720px;margin:0 auto;padding:20px 20px 40px;overflow-wrap:anywhere}\
.asked{color:#9ba6b1;font-size:14px;margin:0 0 24px}\
.hit{margin:0 0 28px}\
.where{display:flex;align-items:center;gap:8px;color:#9ba6b1;font-size:13px;margin:0 0 4px}\
img.mark{background:#e8eef1;border-radius:6px;padding:2px;object-fit:contain}\
.mark{display:inline-block;flex:none;width:22px;height:22px;line-height:22px;border-radius:11px;color:#f1f6fa;text-align:center;font-weight:700;font-size:12px}\
h2{font-size:20px;font-weight:600;line-height:1.35;margin:0 0 6px}\
a{color:#8cc2ff;text-decoration:none}\
a:visited{color:#c3a6ff}\
a:hover{text-decoration:underline}\
button:hover{background:#e8eef1}\
button:focus-visible{outline:2px solid #8cc2ff;outline-offset:2px}\
.brand:visited{color:#f1f6fa}\
.sites{color:#9ba6b1;font-size:15px}\
.about{margin:0;color:#c0c9d1;font-size:15px}\
.about b{color:#f1f6fa}\
.foot{color:#7d8893;font-size:13px;margin:32px 0 0}";

/// The field to search in, holding what was asked.
fn field(asked: &str) -> String {
    // With nothing asked yet, writing begins at once.
    let focus = if asked.is_empty() { " autofocus" } else { "" };
    format!(
        "<form action=\"/\" method=\"get\" role=\"search\"><div class=\"field\">\
         <input type=\"text\"{focus} name=\"q\" value=\"{asked}\" placeholder=\"Søk med Surfy\" \
         aria-label=\"Søk med Surfy\" maxlength=\"{MOST_QUESTION}\"><button>Søk</button></div></form>"
    )
}

/// `text` as markup, with the words that were asked for set in bold.
fn marked(text: &str, question: &str) -> String {
    // The small words that are in every sentence are not set in bold, unless nothing
    // else was asked.
    const SMALL: &[&str] = &[
        "og", "i", "på", "av", "en", "et", "er", "til", "for", "med", "som", "det", "den", "de",
        "å", "om", "the", "of", "and", "a", "in", "to",
    ];
    let all: Vec<String> = words_of(question).collect();
    let mut wanted: Vec<&String> = all
        .iter()
        .filter(|w| !SMALL.contains(&w.as_str()))
        .collect();
    if wanted.is_empty() {
        wanted = all.iter().collect();
    }
    let mut out = String::new();
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match words_of(word).any(|w| wanted.contains(&&w)) {
            true => {
                out.push_str("<b>");
                out.push_str(&escaped(word));
                out.push_str("</b>");
            }
            false => out.push_str(&escaped(word)),
        }
    }
    out
}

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

/// The letter and colour that stand for a site without a picture: of its own name, not
/// of what stands before it, as in `no.wikipedia.org`.
fn sign(place: &str) -> (String, &'static str) {
    const COLOURS: [&str; 6] = [
        "#2f5d7c", "#5b4a7a", "#2f6b57", "#7a5a2f", "#7a3f45", "#3f5a6b",
    ];
    let site = place.split(' ').next().unwrap_or("");
    let mut labels = site.rsplit('.');
    let last = labels.next().unwrap_or("");
    let name = labels.next().unwrap_or(last);
    let letter = name.chars().take(1).flat_map(char::to_uppercase).collect();
    let number = name
        .bytes()
        .fold(0usize, |n, b| n.wrapping_mul(31) + usize::from(b));
    (letter, COLOURS[number % COLOURS.len()])
}

/// The page for a question, or the front page for none.
pub fn page(question: &str, hits: &[Hit], pages: usize, sites: &[&str]) -> String {
    let asked = escaped(question);
    let foot =
        format!("<p class=\"foot\">Surfy søker i {pages} sider fra utvalgte nettsteder.</p>");
    let body = if question.is_empty() {
        let field = field("");
        format!(
            "<div class=\"front\"><img class=\"planet\" src=\"/merke.png\" width=\"64\" height=\"64\" alt=\"\"><h1 class=\"brand\">Surfy</h1>{field}{foot}</div>"
        )
    } else {
        let mut body = format!(
            "<div class=\"top\"><div class=\"in\"><a class=\"brand\" href=\"/\">Surfy</a>{}</div></div>\
             <div class=\"results\">",
            field(&asked)
        );
        match hits.len() {
            0 => {
                body.push_str(&format!(
                    "<p>Ingen treff for «{asked}». Prøv andre eller færre ord.</p>"
                ));
                // What can be searched, so that nobody wonders why nothing was found.
                if !sites.is_empty() {
                    body.push_str("<p class=\"sites\">Surfy har lest:");
                    for (i, site) in sites.iter().enumerate() {
                        if i > 0 {
                            body.push_str(" ·");
                        }
                        let site = escaped(site);
                        body.push_str(&format!(" <a href=\"https://{site}/\">{site}</a>"));
                    }
                    body.push_str("</p>");
                }
            }
            _ => body.push_str(&format!("<p class=\"asked\">Treff for «{asked}»</p>")),
        }
        for hit in hits {
            let place = place(&hit.url);
            // The site's own picture, sent from here: the reader asks nobody else.
            let mark = match &hit.icon {
                Some(host) => format!(
                    "<img class=\"mark\" src=\"/ikon/{}\" width=\"22\" height=\"22\" alt=\"\">",
                    escaped(host)
                ),
                None => {
                    let (letter, colour) = sign(&place);
                    format!(
                        "<span class=\"mark\" style=\"background:{colour}\">{}</span>",
                        escaped(&letter)
                    )
                }
            };
            body.push_str(&format!(
                "<div class=\"hit\"><p class=\"where\">{mark}{place}</p>\
                 <h2><a href=\"{url}\">{title}</a></h2><p class=\"about\">{snippet}</p></div>",
                place = escaped(&place),
                url = escaped(&hit.url),
                title = match hit.title.trim() {
                    "" => escaped(&place),
                    title => escaped(title),
                },
                snippet = marked(&hit.snippet, question),
            ));
        }
        body.push_str(&foot);
        body.push_str("</div>");
        body
    };
    format!(
        "<!doctype html><html lang=\"nb\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">\
         <meta name=\"color-scheme\" content=\"dark\">\
         <link rel=\"icon\" type=\"image/png\" href=\"/merke.png\">\
         <title>{}Surfy</title><style>{STYLE}</style></head><body>{body}</body></html>",
        match question {
            "" => String::new(),
            _ => format!("{asked} – "),
        }
    )
}

/// The sign of Surfy, a planet with a ring, drawn here: four samples to a pixel.
fn planet() -> &'static [u8] {
    static DRAWN: OnceLock<Vec<u8>> = OnceLock::new();
    DRAWN.get_or_init(draw_planet)
}

fn draw_planet() -> Vec<u8> {
    const SIDE: usize = 96;
    // The sums are made on a picture of 128, whatever size is drawn.
    const STEP: f32 = 128.0 / SIDE as f32;
    let mut rows = Vec::with_capacity(SIDE * (1 + SIDE * 4));
    let inside = |x: f32, y: f32| {
        let (dx, dy) = (x - 64.0, y - 64.0);
        let far = (dx * dx + dy * dy).sqrt();
        let ball = (30.0..=40.0).contains(&far);
        // The ring lies flat and a little tilted.
        let (u, v) = (dx * 0.94 - dy * 0.34, dx * 0.34 + dy * 0.94);
        let way = ((u / 58.0).powi(2) + (v / 20.0).powi(2)).sqrt();
        // Behind the ball it is not seen.
        ball || ((0.86..=1.06).contains(&way) && !(far < 40.0 && v < 0.0))
    };
    for y in 0..SIDE {
        rows.push(0);
        for x in 0..SIDE {
            let hit = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]
                .iter()
                .filter(|s| inside((x as f32 + s.0) * STEP, (y as f32 + s.1) * STEP))
                .count();
            rows.extend_from_slice(&[0x9c, 0xc4, 0xee, (hit * 255 / 4) as u8]);
        }
    }
    crate::icon::png_from(SIDE as u32, SIDE as u32, &rows).unwrap_or_default()
}

/// The status line's end, what kind of thing is sent, and it.
type Answer = (&'static str, &'static str, Vec<u8>);

fn html(status: &'static str, page: String) -> Answer {
    (status, "text/html; charset=utf-8", page.into_bytes())
}

/// The status line's end and the page for the first line of a request.
fn answer(request: &str, index: &Index) -> Answer {
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "GET" && method != "HEAD" {
        return html("405 Method Not Allowed", page("", &[], index.len(), &[]));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if let Some(png) = path
        .strip_prefix("/ikon/")
        .and_then(|host| index.icon(host))
    {
        return ("200 OK", "image/png", png.to_vec());
    }
    if path == "/merke.png" || path == "/favicon.ico" {
        return ("200 OK", "image/png", planet().to_vec());
    }
    if path != "/" {
        return html("404 Not Found", page("", &[], index.len(), &[]));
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
    html("200 OK", page(question, &hits, index.len(), &index.sites()))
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
    let (status, kind, body) = {
        let index = index.read().unwrap_or_else(|e| e.into_inner());
        answer(first, &index)
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n\
         Content-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src 'self'\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !first.starts_with("HEAD ") {
        stream.write_all(&body)?;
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
