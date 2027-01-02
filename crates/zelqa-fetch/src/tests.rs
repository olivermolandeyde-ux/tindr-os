// SPDX-License-Identifier: Apache-2.0
//! Against real servers on this machine: TCP through the host's sockets, TLS with a
//! rustls server, and names answered by a pretend name server.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use zelqa_net::tls::{Anchor, TlsError, anchor_of};

use super::*;

const ROOT: &[u8] = include_bytes!("../../zelqa-net/tests/data/rsa-root.der");
const OTHER_ROOT: &[u8] = include_bytes!("../../zelqa-net/tests/data/ec-root.der");
const INT: &[u8] = include_bytes!("../../zelqa-net/tests/data/rsa-int.der");
const LEAF: &[u8] = include_bytes!("../../zelqa-net/tests/data/rsa-leaf.der");
const KEY: &[u8] = include_bytes!("../../zelqa-net/tests/data/rsa-leaf.key.der");

fn anchors(root: &'static [u8]) -> &'static [Anchor<'static>] {
    Box::leak(Box::new([anchor_of(root).expect("a root")]))
}

enum Socket {
    New,
    Datagrams(Vec<Vec<u8>>),
    Stream(TcpStream),
}

/// The host as a machine. Every name that ends in `.test` is this computer, and the
/// ports of web addresses are turned into those the test servers listen on.
struct Host {
    sockets: Vec<Socket>,
    ports: Vec<(u16, u16)>,
    begun: Instant,
    /// What is kept between fetches, how many connections there were, and how many
    /// questions for names.
    pool: Option<crate::Pool>,
    connections: usize,
    questions: usize,
}

impl Host {
    fn new(ports: &[(u16, u16)]) -> Self {
        Host {
            sockets: Vec::new(),
            ports: ports.to_vec(),
            begun: Instant::now(),
            pool: None,
            connections: 0,
            questions: 0,
        }
    }
}

/// The answer of a name server to `query`: 127.0.0.1 for names in `.test`.
fn named(query: &[u8]) -> Vec<u8> {
    let known = query.windows(6).any(|w| w == b"\x04test\x00");
    let mut answer = query.to_vec();
    answer[2] = 0x81;
    answer[3] = if known { 0x80 } else { 0x83 };
    if known {
        answer[7] = 1;
        answer.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 127, 0, 0, 1]);
    }
    answer
}

impl Machine for Host {
    fn open(&mut self, datagrams: bool) -> Option<u64> {
        self.sockets.push(match datagrams {
            true => Socket::Datagrams(Vec::new()),
            false => Socket::New,
        });
        Some(self.sockets.len() as u64 - 1)
    }
    fn connect(&mut self, fd: u64, ip: [u8; 4], port: u16) -> Io<()> {
        let socket = &mut self.sockets[fd as usize];
        if let Socket::Datagrams(_) = socket {
            return Io::Done(());
        }
        let port = self
            .ports
            .iter()
            .find(|p| p.0 == port)
            .map_or(port, |p| p.1);
        match TcpStream::connect((std::net::Ipv4Addr::from(ip), port)) {
            Ok(stream) => {
                stream.set_nonblocking(true).unwrap();
                *socket = Socket::Stream(stream);
                self.connections += 1;
                Io::Done(())
            }
            Err(_) => Io::Failed,
        }
    }
    fn send(&mut self, fd: u64, data: &[u8]) -> Io<usize> {
        match &mut self.sockets[fd as usize] {
            Socket::Datagrams(answers) => {
                answers.push(named(data));
                self.questions += 1;
                Io::Done(data.len())
            }
            Socket::Stream(s) => match s.write(data) {
                Ok(n) => Io::Done(n),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Io::Wait,
                Err(_) => Io::Failed,
            },
            Socket::New => Io::Failed,
        }
    }
    fn receive(&mut self, fd: u64, into: &mut [u8]) -> Io<usize> {
        match &mut self.sockets[fd as usize] {
            Socket::Datagrams(answers) => match answers.pop() {
                Some(a) => {
                    into[..a.len()].copy_from_slice(&a);
                    Io::Done(a.len())
                }
                None => Io::Wait,
            },
            Socket::Stream(s) => match s.read(into) {
                Ok(0) => Io::Closed,
                Ok(n) => Io::Done(n),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Io::Wait,
                Err(_) => Io::Failed,
            },
            Socket::New => Io::Failed,
        }
    }
    fn close(&mut self, fd: u64) {
        self.sockets[fd as usize] = Socket::New;
    }
    fn pool(&mut self) -> Option<&mut crate::Pool> {
        self.pool.as_mut()
    }
    fn name_server(&mut self) -> Option<[u8; 4]> {
        Some([10, 0, 2, 3])
    }
    fn ticks(&mut self) -> u64 {
        self.begun.elapsed().as_millis() as u64 + 1
    }
    fn time(&mut self) -> u64 {
        1_900_000_000
    }
    fn entropy(&mut self, into: &mut [u8]) {
        for (i, byte) in into.iter_mut().enumerate() {
            *byte = i as u8 ^ 0x5a;
        }
    }
}

fn answer_for(request: &str) -> Vec<u8> {
    let path = request.split_whitespace().nth(1).unwrap_or("");
    let body = |status: &str, head: &str, body: &str| {
        format!(
            "HTTP/1.1 {status}\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    };
    match path {
        "/" => body(
            "200 OK",
            "Content-Type: text/html\r\n",
            "<h1>Hei på deg</h1>",
        ),
        "/gammel" => body("301 Moved", "Location: /ny/side\r\n", ""),
        "/ny/side" => body("200 OK", "", "flyttet hit"),
        "/sikker" => body("302 Found", "Location: https://kjede.test/\r\n", ""),
        "/inn" => body(
            "303 See Other",
            "Location: https://kjede.test/vert\r\nSet-Cookie: okt=1; Path=/\r\nSet-Cookie: sikker=1; Secure\r\n",
            "",
        ),
        "/rundt" => body("302 Found", "Location: /rundt\r\n", ""),
        "/uten" => b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nslutt ved lukking".to_vec(),
        "/vert" => body("200 OK", "", request),
        "/varer" => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nmer?".to_vec(),
        "/taus" => Vec::new(),
        _ => body("404 Not Found", "", "finnes ikke"),
    }
}

fn serve<S: Read + Write>(stream: &mut S) -> bool {
    let mut request = Vec::new();
    let mut buf = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
            _ => return false,
        }
    }
    // A server that goes on saying it will answer, and never does.
    if request.starts_with(b"GET /evig ") {
        let again = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(1024);
        while stream.write_all(&again).is_ok() {}
        return false;
    }
    let answer = answer_for(&String::from_utf8_lossy(&request));
    let silent = answer.is_empty();
    let _ = stream.write_all(&answer);
    let _ = stream.flush();
    // One that goes on over the same connection.
    if request.starts_with(b"GET /varer ") {
        return serve(stream);
    }
    silent
}

/// A plain server and a secure one; gives their ports.
#[allow(deprecated)]
fn servers() -> (u16, u16) {
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let secure = TcpListener::bind("127.0.0.1:0").unwrap();
    let ports = (
        plain.local_addr().unwrap().port(),
        secure.local_addr().unwrap().port(),
    );
    std::thread::spawn(move || {
        for mut stream in plain.incoming().flatten() {
            std::thread::spawn(move || {
                if serve(&mut stream) {
                    std::thread::sleep(Duration::from_secs(60));
                }
            });
        }
    });
    let chain = [LEAF, INT].map(|c| CertificateDer::from(c.to_vec()));
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY.to_vec()));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain.to_vec(), key)
        .unwrap();
    let config = Arc::new(config);
    std::thread::spawn(move || {
        for mut stream in secure.incoming().flatten() {
            let config = config.clone();
            std::thread::spawn(move || {
                let mut conn = rustls::ServerConnection::new(config).unwrap();
                let mut tls = rustls::Stream::new(&mut conn, &mut stream);
                serve(&mut tls);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
    ports
}

fn run(address: &str, root: &'static [u8]) -> Result<Page, Error> {
    run_knowing(address, root, None)
}

fn run_knowing(
    address: &str,
    root: &'static [u8],
    cookies: Option<crate::cookies::Cookies>,
) -> Result<Page, Error> {
    let (plain, secure) = servers();
    let mut host = Host::new(&[(80, plain), (443, secure)]);
    let fetch = Fetch::new(address, "GET", Vec::new(), Vec::new(), anchors(root))?;
    let mut fetch = fetch.knowing(cookies);
    let begun = Instant::now();
    loop {
        if let Some(done) = fetch.step(&mut host) {
            return done;
        }
        assert!(begun.elapsed() < Duration::from_secs(10), "no end");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn text(page: &Page) -> String {
    String::from_utf8_lossy(&page.response.body).into_owned()
}

#[test]
fn a_page_is_fetched_plain_and_secure() {
    let page = run("http://kjede.test/", ROOT).unwrap();
    assert_eq!(text(&page), "<h1>Hei på deg</h1>");
    // An address without a scheme is a secure one.
    let page = run("kjede.test", ROOT).unwrap();
    assert_eq!(page.address.text(), "https://kjede.test/");
    assert_eq!(text(&page), "<h1>Hei på deg</h1>");
    let page = run("https://kjede.test/borte", ROOT).unwrap();
    assert_eq!(page.response.status, 404);
}

#[test]
fn redirects_are_followed_and_not_for_ever() {
    let page = run("http://kjede.test/gammel", ROOT).unwrap();
    assert_eq!(page.address.text(), "http://kjede.test/ny/side");
    assert_eq!(text(&page), "flyttet hit");
    let page = run("http://kjede.test/sikker", ROOT).unwrap();
    assert_eq!(page.address.text(), "https://kjede.test/");
    assert_eq!(
        run("http://kjede.test/rundt", ROOT).unwrap_err(),
        Error::TooManyRedirects
    );
}

#[test]
fn what_a_server_wants_remembered_goes_along_where_it_sends_one_on() {
    use crate::cookies::{Asker, Cookies};
    let jar = std::rc::Rc::default();
    let cookies = Cookies {
        jar,
        asker: Asker::Reader(None),
    };
    let page = run_knowing("http://kjede.test/inn", ROOT, Some(cookies.clone())).unwrap();
    // The one that is only for safe connections was not said on one.
    assert!(
        text(&page).contains("\r\nCookie: okt=1\r\n"),
        "{}",
        text(&page)
    );
    let page = run_knowing("https://annet.test/", ROOT, Some(cookies));
    assert!(page.is_err());
    let page = run("https://kjede.test/vert", ROOT).unwrap();
    assert!(!text(&page).contains("Cookie"));
}

#[test]
fn what_is_asked_of_the_server_is_as_a_server_expects() {
    let page = run("https://kjede.test/vert", ROOT).unwrap();
    let asked = text(&page);
    assert!(asked.contains("\r\nHost: kjede.test\r\n"), "{asked}");
    assert!(asked.contains("Accept-Encoding: gzip, br"), "{asked}");
    assert!(asked.contains("Accept-Language: nb-NO,nb;"), "{asked}");
    let page = run("http://kjede.test/uten", ROOT).unwrap();
    assert_eq!(text(&page), "slutt ved lukking");
}

#[test]
fn what_cannot_be_trusted_or_found_says_why() {
    assert_eq!(
        run("https://kjede.test/", OTHER_ROOT).unwrap_err(),
        Error::Tls(TlsError::UnknownIssuer)
    );
    assert_eq!(
        run("https://annet.test/", ROOT).unwrap_err(),
        Error::Tls(TlsError::HostnameMismatch)
    );
    assert_eq!(
        run("https://finnes.ikke/", ROOT).unwrap_err(),
        Error::UnknownName
    );
    assert_eq!(
        run("ftp://kjede.test/", ROOT).unwrap_err(),
        Error::BadAddress
    );
    assert_eq!(run("to ord", ROOT).unwrap_err(), Error::BadAddress);
}

#[test]
fn a_server_that_says_nothing_is_not_waited_for_for_ever() {
    let (plain, _) = servers();
    let mut host = Host::new(&[(80, plain)]);
    let address = "http://kjede.test/taus";
    let mut fetch = Fetch::new(address, "GET", Vec::new(), Vec::new(), anchors(ROOT)).unwrap();
    for _ in 0..20 {
        assert!(fetch.step(&mut host).is_none());
    }
    // Time passes.
    host.begun -= Duration::from_secs(31);
    assert_eq!(fetch.step(&mut host).unwrap().unwrap_err(), Error::TimedOut);
}

#[test]
fn the_roots_browsers_believe_are_there_and_readable() {
    let roots = crate::roots();
    assert!(roots.len() > 90, "{}", roots.len());
    // An answer signed by none of them is not believed.
    let (_, secure) = servers();
    let mut host = Host::new(&[(443, secure)]);
    let mut fetch = Fetch::new("kjede.test", "GET", Vec::new(), Vec::new(), roots).unwrap();
    let begun = Instant::now();
    let why = loop {
        if let Some(done) = fetch.step(&mut host) {
            break done.unwrap_err();
        }
        assert!(begun.elapsed() < Duration::from_secs(10));
    };
    assert_eq!(why, Error::Tls(TlsError::UnknownIssuer));
}

#[test]
fn addresses_are_read_and_followed_as_browsers_do() {
    let base = Url::parse("HTTPS://Example.NO/a/b/c?d=1#e").unwrap();
    assert_eq!(base.text(), "https://example.no/a/b/c?d=1");
    for (link, to) in [
        ("x", "https://example.no/a/b/x"),
        ("../x/./y", "https://example.no/a/x/y"),
        ("../../../..", "https://example.no/"),
        ("/rot", "https://example.no/rot"),
        ("?q=2", "https://example.no/a/b/c?q=2"),
        ("#ned", "https://example.no/a/b/c?d=1"),
        ("//annet.no/x", "https://annet.no/x"),
        ("http://annet.no:8080/", "http://annet.no:8080/"),
        (
            "blåbær på brød/",
            "https://example.no/a/b/bl%C3%A5b%C3%A6r%20p%C3%A5%20br%C3%B8d/",
        ),
    ] {
        assert_eq!(base.join(link).unwrap().text(), to, "{link}");
    }
    assert_eq!(base.join("mailto:hei@example.no"), None);
    assert_eq!(base.join("javascript:alert(1)"), None);
    for bad in [
        "",
        "https://",
        "https://a@b.no/",
        "http://x:0/",
        "https://a b/",
    ] {
        assert_eq!(Url::parse(bad), None, "{bad}");
    }
}

#[test]
fn a_name_with_norwegian_letters_is_looked_up_in_its_ascii_form() {
    let host = |text: &str| Url::parse(text).map(|u| u.host);
    assert_eq!(
        host("https://Blåbærsyltetøy.no/x").as_deref(),
        Some("xn--blbrsyltety-y8ao3x.no")
    );
    assert_eq!(host("bücher.de").as_deref(), Some("xn--bcher-kva.de"));
    assert_eq!(host("www.øl.no").as_deref(), Some("www.xn--l-4ga.no"));
    assert_eq!(host("a∕b.no"), None);
}

#[test]
fn a_server_that_never_stops_talking_does_not_keep_the_caller() {
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (plain, secure) = servers();
        let mut host = Host::new(&[(80, plain), (443, secure)]);
        let anchors = anchors(ROOT);
        let mut fetch = Fetch::new(
            "http://kjede.test/evig",
            "GET",
            Vec::new(),
            Vec::new(),
            anchors,
        )
        .unwrap();
        // Each step gives the caller its turn back, so that the clock is read.
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(2) {
            if let Some(done) = fetch.step(&mut host) {
                panic!("an end: {:?}", done.map(|page| page.response.status));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        said.send(()).unwrap();
    });
    heard
        .recv_timeout(Duration::from_secs(60))
        .expect("step returns");
}

#[test]
fn a_fetch_says_how_far_it_has_come_and_every_failure_has_its_words() {
    let (plain, secure) = servers();
    let mut host = Host::new(&[(80, plain), (443, secure)]);
    let address = "https://kjede.test/";
    let mut fetch = Fetch::new(address, "GET", Vec::new(), Vec::new(), anchors(ROOT)).unwrap();
    let mut seen = vec![fetch.progress()];
    let begun = Instant::now();
    while fetch.step(&mut host).is_none() {
        seen.push(fetch.progress());
        assert!(begun.elapsed() < Duration::from_secs(10), "no end");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(seen[0], 5);
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
    assert!(seen.iter().any(|&p| p >= 20), "{seen:?}");
    assert_eq!(fetch.progress(), 100);
    let all = [
        Error::BadAddress,
        Error::NoNetwork,
        Error::UnknownName,
        Error::Unreachable,
        Error::BadAnswer,
        Error::TooManyRedirects,
        Error::TimedOut,
        Error::Tls(TlsError::Unsupported),
        Error::Tls(TlsError::UnknownIssuer),
        Error::Tls(TlsError::Expired),
    ];
    let alert = |n| Error::Tls(TlsError::PeerAlert(n)).said();
    assert!(alert(40).contains("varsel 40"), "{}", alert(40));
    assert!(alert(70).contains("TLS 1.2"), "{}", alert(70));
    let said: std::collections::BTreeSet<_> = all.iter().map(Error::said).collect();
    assert_eq!(said.len(), all.len());
}

/// A server that sends a piece every twenty seconds, on a clock of its own.
struct Trickle {
    now: u64,
    pieces: std::collections::VecDeque<Vec<u8>>,
    /// Sent over and over when the pieces are gone.
    then: Vec<u8>,
    given: bool,
}

impl Machine for Trickle {
    fn open(&mut self, _datagrams: bool) -> Option<u64> {
        Some(1)
    }
    fn connect(&mut self, _fd: u64, _ip: [u8; 4], _port: u16) -> Io<()> {
        Io::Done(())
    }
    fn send(&mut self, _fd: u64, data: &[u8]) -> Io<usize> {
        Io::Done(data.len())
    }
    fn receive(&mut self, _fd: u64, into: &mut [u8]) -> Io<usize> {
        if self.given {
            return Io::Wait;
        }
        self.given = true;
        let piece = self.pieces.pop_front().unwrap_or_else(|| self.then.clone());
        if piece.is_empty() {
            return Io::Wait;
        }
        into[..piece.len()].copy_from_slice(&piece);
        Io::Done(piece.len())
    }
    fn close(&mut self, _fd: u64) {}
    fn name_server(&mut self) -> Option<[u8; 4]> {
        None
    }
    fn ticks(&mut self) -> u64 {
        self.now
    }
    fn time(&mut self) -> u64 {
        0
    }
    fn entropy(&mut self, _into: &mut [u8]) {}
}

/// Steps a fetch with twenty seconds between, and says how it ended and when.
fn trickled(pieces: &[&str], then: &str) -> (Result<Page, Error>, u64, Vec<u8>) {
    let mut machine = Trickle {
        now: 0,
        pieces: pieces.iter().map(|p| p.as_bytes().to_vec()).collect(),
        then: then.as_bytes().to_vec(),
        given: false,
    };
    let mut fetch = Fetch::new("http://127.0.0.1/", "GET", Vec::new(), Vec::new(), &[]).unwrap();
    let mut seen = Vec::new();
    loop {
        machine.given = false;
        if let Some(end) = fetch.step(&mut machine) {
            return (end, machine.now, seen);
        }
        seen.push(fetch.progress());
        machine.now += 20_000;
        assert!(machine.now < 1_000_000, "no end");
    }
}

#[test]
fn what_still_comes_is_waited_for_but_not_for_ever() {
    let head = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n";
    let (end, when, _) = trickled(&[head, "a", "b", "c", "d", "e", "f"], "");
    assert_eq!(end.expect("a page").response.body, b"abcdef");
    assert!(when > 100_000, "{when}");
    let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
    let more = "x".repeat(2000);
    let (end, when, seen) = trickled(&[head], &more);
    assert_eq!(end.expect_err("no page"), Error::TimedOut);
    assert!((180_000..=220_000).contains(&when), "{when}");
    // With no length said, the line still moves on, and never gets there.
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
    assert!(seen.iter().any(|&p| p > 55), "{seen:?}");
    assert!(seen.iter().all(|&p| p < 100), "{seen:?}");
}

/// What a server sends: the same words, forty times, packed in four ways.
const GZIP: &[u8] = &[
    0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x73, 0xca, 0x39, 0xbc, 0x34, 0xe9,
    0xf0, 0xb2, 0xa2, 0xe2, 0xca, 0x9c, 0x92, 0xd4, 0x92, 0xc3, 0x3b, 0x2a, 0x15, 0x9c, 0x46, 0x45,
    0x46, 0x45, 0x86, 0xac, 0x08, 0x00, 0xb3, 0x65, 0x50, 0x62, 0xd0, 0x02, 0x00, 0x00,
];
const ZLIB: &[u8] = &[
    0x78, 0x9c, 0x73, 0xca, 0x39, 0xbc, 0x34, 0xe9, 0xf0, 0xb2, 0xa2, 0xe2, 0xca, 0x9c, 0x92, 0xd4,
    0x92, 0xc3, 0x3b, 0x2a, 0x15, 0x9c, 0x46, 0x45, 0x46, 0x45, 0x86, 0xac, 0x08, 0x00, 0x03, 0x2a,
    0x69, 0xf0,
];
const RAW: &[u8] = &[
    0x73, 0xca, 0x39, 0xbc, 0x34, 0xe9, 0xf0, 0xb2, 0xa2, 0xe2, 0xca, 0x9c, 0x92, 0xd4, 0x92, 0xc3,
    0x3b, 0x2a, 0x15, 0x9c, 0x46, 0x45, 0x46, 0x45, 0x86, 0xac, 0x08, 0x00,
];
const BROTLI: &[u8] = &[
    0x1b, 0xcf, 0x02, 0xf8, 0x45, 0x27, 0x47, 0x1a, 0x71, 0x84, 0x6d, 0xd9, 0xa9, 0x2e, 0x21, 0x14,
    0x70, 0xfe, 0xa8, 0x30, 0x42, 0x00, 0x1e, 0x87, 0x36, 0x74, 0xd5, 0x03, 0x26, 0xf5, 0x63,
];

/// Answers as many requests as `most` on each connection, and then hangs up without a
/// word. What is asked for says how the answer is packed.
fn lasting_server(most: usize) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                for _ in 0..most {
                    let mut request = Vec::new();
                    let mut byte = [0u8; 1];
                    while !request.ends_with(b"\r\n\r\n") {
                        match stream.read(&mut byte) {
                            Ok(1) => request.push(byte[0]),
                            _ => return,
                        }
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    let path = request.split_whitespace().nth(1).unwrap_or("");
                    let (how, body) = match path {
                        "/gzip" => ("gzip", GZIP),
                        "/deflate" => ("deflate", ZLIB),
                        "/raw" => ("deflate", RAW),
                        "/br" => ("br", BROTLI),
                        "/galt" => ("br", GZIP),
                        "/ikke" => ("gzip", &b"slik"[..]),
                        _ => ("identity", &b"slik"[..]),
                    };
                    let long = body.len();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Encoding: {how}\r\nContent-Length: {long}\r\n\r\n"
                    );
                    let body = if request.starts_with("HEAD") {
                        &[]
                    } else {
                        body
                    };
                    let _ = stream.write_all(&[head.as_bytes(), body].concat());
                }
            });
        }
    });
    port
}

fn asked(host: &mut Host, method: &str, address: &str) -> Result<Page, Error> {
    let mut fetch = Fetch::new(address, method, Vec::new(), Vec::new(), anchors(ROOT))?;
    let begun = Instant::now();
    loop {
        if let Some(done) = fetch.step(host) {
            return done;
        }
        assert!(begun.elapsed() < Duration::from_secs(10), "no end");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn what_was_packed_for_the_way_is_unpacked() {
    let mut host = Host::new(&[(80, lasting_server(1))]);
    let words = "Blåbærsyltetøy ".repeat(40);
    for how in ["gzip", "deflate", "raw", "br"] {
        let page = asked(&mut host, "GET", &format!("http://a.test/{how}")).unwrap();
        assert_eq!(text(&page), words, "{how}");
        let said = page.response.headers.iter().map(|h| h.0.as_str());
        assert_eq!(said.collect::<Vec<_>>(), [""; 0], "it is no longer so");
    }
    // One that is not packed after all is taken as it is, and one that is broken is not.
    let page = asked(&mut host, "GET", "http://a.test/ikke").unwrap();
    assert_eq!(text(&page), "slik");
    let broken = asked(&mut host, "GET", "http://a.test/galt");
    assert_eq!(broken.unwrap_err(), Error::BadAnswer);
}

#[test]
fn a_connection_carries_one_fetch_after_another() {
    let mut host = Host::new(&[(80, lasting_server(3))]);
    host.pool = Some(crate::Pool::default());
    for _ in 0..3 {
        assert_eq!(
            text(&asked(&mut host, "GET", "http://a.test/").unwrap()),
            "slik"
        );
    }
    assert_eq!((host.connections, host.questions), (1, 1));
    // The server has hung up by now: another is made, and nobody notices.
    let page = asked(&mut host, "HEAD", "http://a.test/").unwrap();
    assert_eq!((page.response.status, text(&page).as_str()), (200, ""));
    assert_eq!((host.connections, host.questions), (2, 1));
    // What a form sends goes over one of its own, for it must not be sent twice.
    asked(&mut host, "POST", "http://a.test/").unwrap();
    assert_eq!(host.connections, 3);
    // Another server is another connection.
    asked(&mut host, "GET", "http://b.test/").unwrap();
    assert_eq!((host.connections, host.questions), (4, 2));
}

#[test]
fn a_secure_connection_is_used_again_too_when_the_server_goes_on() {
    let (_, secure) = servers();
    let mut host = Host::new(&[(443, secure)]);
    host.pool = Some(crate::Pool::default());
    // This server says that it closes, and is believed.
    for _ in 0..2 {
        asked(&mut host, "GET", "https://kjede.test/").unwrap();
    }
    assert_eq!(host.connections, 2);
    for _ in 0..4 {
        let page = asked(&mut host, "GET", "https://kjede.test/varer").unwrap();
        assert_eq!(text(&page), "mer?");
    }
    assert_eq!(host.connections, 3);
    // A plain page is not asked for over it, nor a secure one over a plain one.
    let plain = asked(&mut host, "GET", "http://kjede.test/varer");
    assert_eq!(plain.unwrap_err(), Error::Unreachable);
}
