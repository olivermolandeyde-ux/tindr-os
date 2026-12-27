// SPDX-License-Identifier: Apache-2.0

use crate::crawl::{Limits, crawl};
use crate::index::{Document, Index};
use crate::net::{Web, is_inside};
use crate::robots::Rules;
use crate::server::{serve, unescaped};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

#[test]
fn robots_rules_are_obeyed() {
    let text = "User-agent: *\nDisallow: /hemmelig\nAllow: /hemmelig/apen\n\
                Disallow: /*.pdf$\nCrawl-delay: 7\n\nUser-agent: annen\nDisallow: /\n";
    let rules = Rules::parse(text, "surfy");
    assert!(rules.allows("/") && rules.allows("/hemmelig/apen/side"));
    assert!(!rules.allows("/hemmelig") && !rules.allows("/a/b.pdf"));
    assert!(rules.allows("/a/b.pdf?x=1"));
    assert_eq!(rules.delay, Some(7));
    let own = Rules::parse(
        "User-agent: *\nDisallow:\nUser-agent: Surfy\nDisallow: /",
        "surfy",
    );
    assert!(!own.allows("/side"));
    assert!(!Rules::nothing().allows("/"));
}

#[test]
fn the_server_never_reaches_its_own_networks() {
    for ip in [
        [127, 0, 0, 1],
        [10, 1, 2, 3],
        [192, 168, 1, 1],
        [169, 254, 169, 254],
        [168, 63, 129, 16],
        [100, 64, 0, 1],
        [0, 0, 0, 0],
    ] {
        assert!(is_inside(ip), "{ip:?}");
    }
    assert!(!is_inside([1, 1, 1, 1]));
    assert!(Web::new(false).get("http://127.0.0.1:9/").is_err());
}

fn document(url: &str, title: &str, text: &str) -> Document {
    Document {
        url: url.into(),
        title: title.into(),
        text: text.into(),
    }
}

#[test]
fn the_best_answer_comes_first_and_the_index_survives_a_restart() {
    let mut index = Index::default();
    index.add(document("u1", "Vafler", "oppskrift med egg og mel"));
    index.add(document(
        "u2",
        "Brød",
        "her nevnes vafler en gang blant mye annet brød og gjær",
    ));
    index.add(document("u3", "Blåbær", "syltetøy av BLÅBÆR fra skogen"));
    let urls = |q: &str| {
        let hits = index.search(q, 10);
        hits.into_iter().map(|h| h.url).collect::<Vec<_>>()
    };
    assert_eq!(urls("vafler"), ["u1", "u2"]);
    assert_eq!(urls("Blåbær"), ["u3"]);
    assert_eq!(urls("vafler gjær")[0], "u2", "both words beat one");
    assert!(urls("elefant").is_empty() && urls("").is_empty());
    assert!(index.search("skogen", 1)[0].snippet.contains("skogen"));
    let path = std::env::temp_dir().join(format!("surfy-test-{}", std::process::id()));
    index.save(&path).unwrap();
    let again = Index::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(again.search("vafler", 10), index.search("vafler", 10));
}

/// A site on this machine; gives its address and the paths asked for.
fn site() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
            log.lock().unwrap().push(path.clone());
            let (status, body) = match path.as_str() {
                "/robots.txt" => (200, "User-agent: *\nDisallow: /nei"),
                "/" => (
                    200,
                    "<title>Hjem</title><nav>meny</nav><p>velkommen til fjellet</p>\
                     <a href=/tur>tur</a><a href=nei/side>nei</a><a href=/skjult>s</a>\
                     <a href=http://annet.invalid/>ut</a><a href=/borte>b</a>",
                ),
                "/tur" => (
                    200,
                    "<title>Tur</title><p>en tur til toppen</p><a href=/>hjem</a>",
                ),
                "/skjult" => (
                    200,
                    "<meta name=robots content=noindex><p>skjult toppen</p>",
                ),
                _ => (404, "borte"),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (address, asked)
}

#[test]
fn a_site_is_read_as_it_allows() {
    let (address, asked) = site();
    let limits = Limits {
        pages_per_site: 20,
        delay: Duration::from_millis(1),
        publish_every: 1,
        local: true,
    };
    let mut seen = Vec::new();
    let index = crawl(
        &[format!("{address}/")],
        limits,
        &mut |_| {},
        &mut |so_far| {
            seen.push(so_far.len());
        },
    );
    assert_eq!(seen, [1, 2], "handed over while the reading goes on");
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked[0], "/robots.txt");
    assert!(!asked.iter().any(|p| p.starts_with("/nei")), "{asked:?}");
    assert_eq!(asked.iter().filter(|p| *p == "/").count(), 1);
    assert_eq!(
        index.len(),
        2,
        "the hidden and the missing page are not kept"
    );
    assert_eq!(index.search("toppen", 9)[0].title, "Tur");
    assert!(
        index.search("meny", 9).is_empty(),
        "menus are not words of a page"
    );
}

#[test]
fn the_search_page_answers_and_lets_no_markup_through() {
    let mut index = Index::default();
    index.add(document(
        "https://a.no/\"><script>",
        "<b>fet</b>",
        "ord <script>x</script> blåbær",
    ));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener, Arc::new(RwLock::new(index))));
    let ask = |target: &str| {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut all = String::new();
        stream.read_to_string(&mut all).unwrap();
        all
    };
    let found = ask("/?q=bl%C3%A5b%C3%A6r");
    assert!(found.starts_with("HTTP/1.1 200") && found.contains("Treff for «blåbær»"));
    assert!(found.contains("&lt;b&gt;fet&lt;/b&gt;") && !found.contains("<script>"));
    let echo = ask("/?q=%3Cimg+src%3Dx%3E");
    assert!(echo.contains("&lt;img src=x&gt;") && !echo.contains("<img"));
    assert!(ask("/annet").starts_with("HTTP/1.1 404"));
    assert_eq!(unescaped("a+b%2Bc%zz%"), "a b+c%zz%");
}

#[test]
fn a_site_cannot_fill_the_memory_with_rules() {
    let many = "Disallow: /x\n".repeat(5000);
    let rules = Rules::parse(&format!("User-agent: *\n{many}Disallow: /sist\n"), "surfy");
    assert!(!rules.allows("/x"));
    assert!(rules.allows("/sist"), "rules past the most are not kept");
}

/// A site that takes its time over every answer.
fn slow_site(wait: Duration) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let robots = buf[..n].starts_with(b"GET /robots.txt");
            std::thread::sleep(wait);
            let (status, body) = match robots {
                true => (404, ""),
                false => (200, "<title>Sen</title><p>etter lang tid</p>"),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

#[test]
fn a_slow_site_does_not_hold_back_the_others() {
    let slow = slow_site(Duration::from_millis(900));
    let (quick, asked) = site();
    let limits = Limits {
        pages_per_site: 20,
        delay: Duration::from_millis(1),
        publish_every: 1,
        local: true,
    };
    let started = std::time::Instant::now();
    let mut times = Vec::new();
    // The slow one is named first, and the quick one twice: it is read once.
    let index = crawl(
        &[
            format!("{slow}/"),
            format!("{quick}/"),
            format!("{quick}/tur"),
        ],
        limits,
        &mut |_| {},
        &mut |_| times.push(started.elapsed()),
    );
    assert_eq!(index.len(), 3);
    assert!(times[1] < Duration::from_millis(800), "{times:?}");
    assert!(times[2] >= Duration::from_millis(1800), "{times:?}");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.iter().filter(|p| *p == "/robots.txt").count(), 1);
}

#[test]
fn what_is_read_of_a_page_is_its_content_and_not_its_menus() {
    let at = zelqa_fetch::Url::parse("https://sted.no/a").unwrap();
    let story = "Fjellet er høyt og blått. ".repeat(12);
    let page = format!(
        "<body><a href='#innhold'>Hopp til innholdet</a><header role=banner>Meny</header>\
         <aside>Reklame</aside><button>Lukk</button><main><h1>Fjell</h1><p>{story}</p></main>\
         <div>Mer fra oss</div></body>"
    );
    let read = crate::text::read(&page, &at);
    assert!(
        read.text.starts_with("Fjell Fjellet er høyt"),
        "{}",
        read.text
    );
    for around in ["Hopp", "Meny", "Reklame", "Lukk", "Mer fra"] {
        assert!(!read.text.contains(around), "{around}: {}", read.text);
    }
    // A page whose content element is next to empty is read whole.
    let thin = "<body><main><p>Kort.</p></main><p>Selve teksten står her.</p></body>";
    assert!(crate::text::read(thin, &at).text.contains("Selve teksten"));
}

#[test]
fn a_hit_says_where_it_is_in_words_and_looks_like_something() {
    let hit = |title: &str, snippet: &str| crate::index::Hit {
        url: "https://www.sted.no/om/norges-fjell?x=1".into(),
        title: title.into(),
        snippet: snippet.into(),
    };
    let page = crate::server::page("fjell", &[hit("Fjell", "Høyt.")], 3);
    assert!(
        page.contains("</span>sted.no › om › norges fjell</p>"),
        "{page}"
    );
    assert!(page.contains("class=\"hit\""), "{page}");
    // The field holds what was asked, and asks this server again.
    assert!(page.contains("<form action=\"/\" method=\"get\""));
    assert!(page.contains("name=\"q\" value=\"fjell\""));
    // The words asked for stand out, and nothing of a page gets in as markup.
    let marked = crate::server::page("høyt \"<i>", &[hit("<i>", "Det er Høyt her <script>")], 1);
    assert!(
        marked.contains("<b>Høyt</b> her &lt;script&gt;"),
        "{marked}"
    );
    assert!(
        marked.contains("value=\"høyt &quot;&lt;i&gt;\""),
        "{marked}"
    );
    assert!(!marked.contains("<i>") && !marked.contains("<script>"));
    let front = crate::server::page("", &[], 7);
    assert!(front.contains("class=\"front\"") && front.contains("name=\"q\" value=\"\""));
}
