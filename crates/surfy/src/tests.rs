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
        icon: None,
    };
    let page = crate::server::page("fjell", &[hit("Fjell", "Høyt.")], 3, &[]);
    assert!(
        page.contains("</span>sted.no › om › norges fjell</p>"),
        "{page}"
    );
    assert!(page.contains("class=\"hit\""), "{page}");
    // The field holds what was asked, and asks this server again.
    assert!(page.contains("<form action=\"/\" method=\"get\""));
    assert!(page.contains("name=\"q\" value=\"fjell\""));
    // The words asked for stand out, and nothing of a page gets in as markup.
    let marked = crate::server::page(
        "høyt \"<i>",
        &[hit("<i>", "Det er Høyt her <script>")],
        1,
        &[],
    );
    assert!(
        marked.contains("<b>Høyt</b> her &lt;script&gt;"),
        "{marked}"
    );
    assert!(
        marked.contains("value=\"høyt &quot;&lt;i&gt;\""),
        "{marked}"
    );
    assert!(!marked.contains("<i>") && !marked.contains("<script>"));
    let front = crate::server::page("", &[], 7, &[]);
    assert!(front.contains("class=\"front\"") && front.contains("name=\"q\" value=\"\""));
}

/// An icon file with one bitmap of `side` by `side`: blue above red, one pixel unseen.
fn ico(side: u8) -> Vec<u8> {
    let w = usize::from(side);
    let mut picture = Vec::new();
    for n in [40u32, u32::from(side), 2 * u32::from(side)] {
        picture.extend_from_slice(&n.to_le_bytes());
    }
    picture.extend_from_slice(&[1, 0, 24, 0]);
    picture.extend_from_slice(&[0; 24]);
    let row = (w * 24).div_ceil(32) * 4;
    for y in 0..w {
        // From the bottom: the lower half red, the upper blue.
        let colour: [u8; 3] = if y < w / 2 { [0, 0, 255] } else { [255, 0, 0] };
        let mut line: Vec<u8> = colour.iter().copied().cycle().take(3 * w).collect();
        line.resize(row, 0);
        picture.extend(line);
    }
    let through = w.div_ceil(32) * 4;
    let mut mask = vec![0u8; through * w];
    // The bottom row's first pixel is not to be seen.
    mask[0] = 0x80;
    picture.extend(mask);
    let mut file = vec![0, 0, 1, 0, 1, 0, side, side, 0, 0, 1, 0, 24, 0];
    file.extend_from_slice(&u32::try_from(picture.len()).unwrap().to_le_bytes());
    file.extend_from_slice(&22u32.to_le_bytes());
    file.extend(picture);
    file
}

#[test]
fn a_sites_picture_is_made_into_a_png_the_browser_can_read() {
    let png = crate::icon::png_of(&ico(16)).expect("a picture");
    let read = zelqa_png::decode(&png).expect("a PNG");
    assert_eq!((read.width(), read.height()), (16, 16));
    let at = |x, y| {
        let p = read.pixel(x, y).expect("a pixel");
        [p.r, p.g, p.b, p.a]
    };
    assert_eq!(at(0, 0), [0, 0, 255, 255]);
    assert_eq!(at(5, 15), [255, 0, 0, 255]);
    assert_eq!(at(0, 15)[3], 0);
    // A PNG is taken as it is; what is neither, or cut short, gives nothing.
    assert_eq!(crate::icon::png_of(&png), Some(png.clone()));
    let file = ico(16);
    for end in 0..file.len() {
        let _ = crate::icon::png_of(&file[..end]);
    }
    assert_eq!(crate::icon::png_of(b"<!doctype html>"), None);
    assert_eq!(crate::icon::png_of(&file[..100]), None);
}

#[test]
fn a_hit_shows_its_sites_picture_which_is_kept_and_served_from_here() {
    let png = crate::icon::png_of(&ico(8)).expect("a picture");
    let mut index = Index::default();
    index.add(document("https://a.no:443/x", "Fjell", "et fjell"));
    index.add(document("https://b.no/y", "Fjell to", "et fjell til"));
    index.set_icon("a.no", png.clone());
    index.set_icon("../ondt", png.clone());
    assert_eq!(index.icon("../ondt"), None);
    let path = std::env::temp_dir().join(format!("surfy-icons-{}", std::process::id()));
    index.save(&path).unwrap();
    let again = Index::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(again.icon("a.no"), Some(png.as_slice()));
    assert_eq!(again.len(), 2);
    let page = crate::server::page("fjell", &again.search("fjell", 5), 2, &[]);
    assert!(
        page.contains("<img class=\"mark\" src=\"/ikon/a.no\""),
        "{page}"
    );
    assert!(page.contains("\">B</span>b.no"), "{page}");
    assert!(!page.contains("/ikon/b.no"));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let shared = Arc::new(std::sync::RwLock::new(again));
    std::thread::spawn(move || crate::server::serve(listener, shared));
    let ask = |path: &str| {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut got = Vec::new();
        stream.read_to_end(&mut got).unwrap();
        got
    };
    let picture = ask("/ikon/a.no");
    assert!(picture.starts_with(b"HTTP/1.1 200"));
    assert!(picture.windows(9).any(|w| w == b"image/png"));
    assert!(picture.ends_with(&png));
    assert!(ask("/ikon/b.no").starts_with(b"HTTP/1.1 404"));
}

#[test]
fn a_sites_picture_is_fetched_from_where_the_page_says_and_else_the_usual_place() {
    let limits = Limits {
        pages_per_site: 2,
        delay: Duration::from_millis(1),
        publish_every: 10,
        local: true,
    };
    // What the front page points to, and what there is at the usual place.
    for (head, pointed, usual) in [
        ("<link rel=icon href=/eget.png>", true, false),
        ("<link rel=\"shortcut icon\" href=/borte.png>", false, true),
        ("", false, true),
    ] {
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
                let (status, kind, body) = match path.as_str() {
                    "/" => (
                        200,
                        "text/html",
                        format!("{head}<title>Hjem</title><p>fjell</p>").into_bytes(),
                    ),
                    "/eget.png" => (200, "image/png", crate::icon::png_of(&ico(4)).unwrap()),
                    "/favicon.ico" => (200, "image/x-icon", ico(8)),
                    _ => (404, "text/plain", Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        let index = crawl(&[format!("{address}/")], limits, &mut |_| {}, &mut |_| {});
        let png = index.icon("127.0.0.1").expect("a picture");
        let side = zelqa_png::decode(png).unwrap().width();
        let asked = asked.lock().unwrap().clone();
        assert_eq!(side, if pointed { 4 } else { 8 }, "{head}: {asked:?}");
        assert_eq!(
            asked.iter().any(|p| p == "/favicon.ico"),
            usual,
            "{asked:?}"
        );
    }
}

#[test]
fn menus_are_left_out_where_a_page_names_no_main_part() {
    let at = zelqa_fetch::Url::parse("https://sted.no/a").unwrap();
    let story = "Fjellet er høyt og blått. ".repeat(12);
    let page = format!(
        "<body><a href='#x'>Hopp til innhold</a><a class=skip-link href='#y'>Videre</a><div role=navigation>Meny</div><aside>Reklame</aside>\
         <p><button>Lukk</button></p><h2><button>Spørsmål</button></h2>\
         <article><p>Første. {story}</p></article><article><p>Andre sak.</p></article></body>"
    );
    let text = crate::text::read(&page, &at).text;
    for around in ["Hopp", "Videre", "Meny", "Reklame", "Lukk"] {
        assert!(!text.contains(around), "{around}: {text}");
    }
    // Both articles, and the heading that is a button.
    assert!(text.contains("Første") && text.contains("Andre sak") && text.contains("Spørsmål"));
    // With one article only, that is the content.
    let alone = format!("<body><div>Utenom</div><article><p>{story}</p></article></body>");
    assert!(!crate::text::read(&alone, &at).text.contains("Utenom"));
}

#[test]
fn nothing_of_a_page_is_markup_even_where_it_is_bold_and_long_places_are_cut() {
    let hit = crate::index::Hit {
        url: format!("https://no.wikipedia.org/a/b/c/{}", "d".repeat(50)),
        title: "t".into(),
        snippet: "<img/onerror=x>fjell og i dalen".into(),
        icon: None,
    };
    let page = crate::server::page("fjell i og img", std::slice::from_ref(&hit), 1, &[]);
    assert!(
        page.contains("<b>&lt;img/onerror=x&gt;fjell</b> og i dalen"),
        "{page}"
    );
    assert!(!page.contains("<img/"));
    // The letter is of the site's own name, and only three steps of the way are shown.
    assert!(
        page.contains(">W</span>no.wikipedia.org › a › b › c</p>"),
        "{page}"
    );
    let long = crate::index::Hit {
        url: format!("https://a.no/{}", "x".repeat(50)),
        ..hit
    };
    let page = crate::server::page("og", &[long], 1, &[]);
    assert!(
        page.contains(&format!("a.no › {}…</p>", "x".repeat(31))),
        "{page}"
    );
    assert!(
        page.contains("<b>og</b>"),
        "a small word asked alone stands out"
    );
    for rule in [
        "overflow-wrap:anywhere",
        "min-width:0",
        "flex-wrap:wrap",
        "focus-within",
    ] {
        assert!(page.contains(rule), "{rule}");
    }
}

#[test]
fn the_reading_stays_outside_its_own_networks_unless_told() {
    let (address, asked) = site();
    assert!(
        crate::net::Web::new(false)
            .get(&format!("{address}/"))
            .is_err()
    );
    assert!(asked.lock().unwrap().is_empty());
    assert!(
        crate::net::Web::new(true)
            .get(&format!("{address}/"))
            .is_ok()
    );
}

/// An icon file of one bitmap: `side` wide, `depth` bits, with its colours and rows.
fn icon_of_rows(side: u8, depth: u8, colours: &[u8], rows: &[u8]) -> Vec<u8> {
    let w = if side == 0 { 256u32 } else { u32::from(side) };
    let mut picture = Vec::new();
    for n in [40u32, w, 2 * w] {
        picture.extend_from_slice(&n.to_le_bytes());
    }
    picture.extend_from_slice(&[1, 0, depth, 0]);
    picture.extend_from_slice(&[0; 16]);
    picture.extend_from_slice(&u32::try_from(colours.len() / 4).unwrap().to_le_bytes());
    picture.extend_from_slice(&[0; 4]);
    picture.extend_from_slice(colours);
    picture.extend_from_slice(rows);
    picture.resize(
        picture.len() + (w as usize).div_ceil(32) * 4 * w as usize,
        0,
    );
    let mut file = vec![0, 0, 1, 0, 1, 0, side, side, 0, 0, 1, 0, depth, 0];
    file.extend_from_slice(&u32::try_from(picture.len()).unwrap().to_le_bytes());
    file.extend_from_slice(&22u32.to_le_bytes());
    file.extend(picture);
    file
}

#[test]
fn icons_of_every_kind_come_out_right_or_not_at_all() {
    let first = |png: &[u8]| {
        let p = zelqa_png::decode(png).unwrap().pixel(0, 0).unwrap();
        [p.r, p.g, p.b, p.a]
    };
    // Numbered colours, held as blue, green, red.
    let colours = [1, 2, 3, 0, 10, 20, 30, 0];
    let rows = [1u8, 1, 1, 1].repeat(4);
    let numbered = crate::icon::png_of(&icon_of_rows(4, 8, &colours, &rows)).unwrap();
    assert_eq!(first(&numbered), [30, 20, 10, 255]);
    // Thirty-two bits say themselves how much is seen through.
    let soft = crate::icon::png_of(&icon_of_rows(2, 32, &[], &[9, 8, 7, 128].repeat(4)));
    assert_eq!(first(&soft.unwrap()), [7, 8, 9, 128]);
    // A large one is made smaller, not thrown away.
    let large = icon_of_rows(0, 32, &[], &[9, 8, 7, 255].repeat(256 * 256));
    let large = crate::icon::png_of(&large).expect("a picture");
    assert_eq!(zelqa_png::decode(&large).unwrap().width(), 64);
    // A PNG must unpack, and may be no larger than is kept.
    let good = crate::icon::png_of(&ico(8)).unwrap();
    let mut broken = good.clone();
    let at = broken.len() - 20;
    broken[at] ^= 0xff;
    assert_eq!(crate::icon::png_of(&broken), None);
    let mut long = good;
    long.resize(crate::icon::MOST_ICON + 1, 0);
    assert_eq!(crate::icon::png_of(&long), None);
}

#[test]
fn a_page_may_point_to_an_apple_icon_and_only_a_readable_one() {
    let at = zelqa_fetch::Url::parse("https://a.no/x/").unwrap();
    let page = "<link rel=icon href=a.ico><link rel=apple-touch-icon href=b.png>\
                <link rel=icon href=c.svg><link rel=stylesheet href=d.css>";
    let found = crate::text::read(page, &at).icons;
    assert_eq!(
        found,
        ["https://a.no:443/x/b.png", "https://a.no:443/x/a.ico"]
            .map(|u| { at.join(u).unwrap().text() })
    );
}

#[test]
fn a_picture_is_not_fetched_from_another_site_or_past_its_rules() {
    let (elsewhere, other) = site();
    for (rules, head) in [
        ("", format!("<link rel=icon href={elsewhere}/a.png>")),
        (
            "User-agent: *\nDisallow: /eget.png\nDisallow: /favicon.ico",
            String::from("<link rel=icon href=/eget.png>"),
        ),
    ] {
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
                log.lock()
                    .unwrap()
                    .push((path.clone(), std::time::Instant::now()));
                let body = match path.as_str() {
                    "/robots.txt" => rules.to_string(),
                    _ => format!("{head}<title>Hjem</title><p>fjell</p>"),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 X\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let limits = Limits {
            pages_per_site: 1,
            delay: Duration::from_millis(120),
            publish_every: 10,
            local: true,
        };
        crawl(&[format!("{address}/")], limits, &mut |_| {}, &mut |_| {});
        let asked = asked.lock().unwrap().clone();
        let paths: Vec<&str> = asked.iter().map(|a| a.0.as_str()).collect();
        if rules.is_empty() {
            assert_eq!(paths, ["/robots.txt", "/", "/favicon.ico"]);
            // The picture waits its turn like a page.
            assert!(asked[2].1 - asked[1].1 >= Duration::from_millis(110));
        } else {
            assert_eq!(paths, ["/robots.txt", "/"]);
        }
    }
    assert!(
        other.lock().unwrap().is_empty(),
        "another site is not asked"
    );
}

#[test]
fn the_pages_say_what_they_must_to_the_browser() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let mut index = Index::default();
    index.add(document("https://snl.no/a", "A", "fjell"));
    index.add(document("https://snl.no/b", "B", "dal"));
    index.add(document("https://vg.no/c", "C", "sjø"));
    assert_eq!(index.sites(), ["snl.no", "vg.no"]);
    let shared = Arc::new(std::sync::RwLock::new(index));
    std::thread::spawn(move || crate::server::serve(listener, shared));
    let ask = |path: &str| {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut got = Vec::new();
        stream.read_to_end(&mut got).unwrap();
        got
    };
    let text = |path: &str| String::from_utf8_lossy(&ask(path)).into_owned();
    let front = text("/");
    assert!(front.contains("default-src 'none'; style-src 'unsafe-inline'; img-src 'self'"));
    assert!(front.contains("autofocus") && front.contains("src=\"/merke.png\""));
    let none = text("/?q=ingenting");
    assert!(none.contains("Surfy har lest: <a href=\"https://snl.no/\">snl.no</a> · <a"));
    assert!(!none.contains("autofocus"));
    assert!(text("/?q=fjell").contains("a:visited{"));
    for path in ["/merke.png", "/favicon.ico"] {
        let got = ask(path);
        let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let png = zelqa_png::decode(&got[at + 4..]).expect("a picture");
        assert_eq!(png.width(), 96, "{path}");
        assert!(got.len() < crate::icon::MOST_ICON, "{path}");
    }
    assert!(text("/ikon/snl.no/../x").starts_with("HTTP/1.1 404"));
    // A piece from further into a text says that it is.
    let hit = document(
        "https://a.no/",
        "T",
        &format!("{}fjell slutt", "ord ".repeat(20)),
    );
    let mut index = Index::default();
    index.add(hit);
    assert!(index.search("fjell", 1)[0].snippet.starts_with("… ord"));
}

#[test]
fn links_within_a_page_keep_their_words_unless_they_skip_the_menus() {
    let at = zelqa_fetch::Url::parse("https://sted.no/a").unwrap();
    let page = "<body><h2 id=a><a href='#a'>Fjordoverskrift</a></h2>\
                <p>Se <a href='#h'>historien</a> under.</p><a href='#i'>Skip to content</a></body>";
    let text = crate::text::read(page, &at).text;
    assert_eq!(text, "Fjordoverskrift Se historien under.");
}

#[test]
fn a_picture_too_wide_or_too_heavy_is_not_kept() {
    let png = |w: u32, h: u32, fill: fn(usize) -> u8| {
        let mut rows = Vec::new();
        for y in 0..h as usize {
            rows.push(0);
            rows.extend((0..w as usize * 4).map(|x| fill(y * 7919 + x)));
        }
        crate::icon::png_from(w, h, &rows).unwrap()
    };
    let flat = |_| 7;
    assert!(crate::icon::png_of(&png(256, 1, flat)).is_some());
    assert_eq!(crate::icon::png_of(&png(257, 1, flat)), None);
    assert_eq!(crate::icon::png_of(&png(1, 257, flat)), None);
    let heavy = png(200, 200, |i| (i % 251) as u8);
    assert!(heavy.len() > crate::icon::MOST_ICON && zelqa_png::decode(&heavy).is_ok());
    assert_eq!(crate::icon::png_of(&heavy), None);
    let named = crate::server::page("x", &[], 0, &["<i>", "a.no"]);
    assert!(
        named.contains("&lt;i&gt;</a> · <a") && !named.contains("<i>"),
        "{named}"
    );
}

#[test]
fn a_picture_sent_on_to_another_site_is_not_taken() {
    // Another site, which has a picture to give.
    let there = TcpListener::bind("127.0.0.1:0").unwrap();
    let elsewhere = format!("http://{}", there.local_addr().unwrap());
    let other = Arc::new(Mutex::new(0));
    let asked = other.clone();
    std::thread::spawn(move || {
        for stream in there.incoming() {
            let mut stream = stream.unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            *asked.lock().unwrap() += 1;
            let body = ico(8);
            let head = format!(
                "HTTP/1.1 200 X\r\nContent-Type: image/x-icon\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = request.split_whitespace().nth(1).unwrap_or("");
            let (status, more, body) = match path {
                "/" => (200, String::new(), "<title>Hjem</title><p>fjell</p>"),
                "/favicon.ico" => (302, format!("Location: {elsewhere}/bilde\r\n"), ""),
                _ => (404, String::new(), ""),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\n{more}Content-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let limits = Limits {
        pages_per_site: 1,
        delay: Duration::from_millis(1),
        publish_every: 10,
        local: true,
    };
    let index = crawl(&[format!("{address}/")], limits, &mut |_| {}, &mut |_| {});
    assert_eq!(index.len(), 1);
    assert!(index.icon("127.0.0.1").is_none());
    // It was followed there, so only the check of where it came from kept it out.
    assert!(*other.lock().unwrap() > 0);
}

#[test]
fn a_bitmap_that_claims_to_be_huge_is_refused_without_harm() {
    for side in [257u32, 1 << 16, 1 << 30, u32::MAX] {
        let mut file = icon_of_rows(4, 32, &[], &[1, 2, 3, 255].repeat(16));
        // The width and height in the bitmap's own header.
        file[26..30].copy_from_slice(&side.to_le_bytes());
        file[30..34].copy_from_slice(&side.saturating_mul(2).to_le_bytes());
        assert_eq!(crate::icon::png_of(&file), None, "{side}");
    }
}
