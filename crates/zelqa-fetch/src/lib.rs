// SPDX-License-Identifier: Apache-2.0
//! Fetching a web address, a step at a time: the name is looked up, a connection made,
//! TLS set up when the address is secure, the request sent and the answer read, and a
//! redirect followed. Nothing waits: [`Fetch::step`] does what can be done now and
//! returns, so that a window stays alive while a page is on its way.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod cookies;
mod packed;
mod pool;
mod url;

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use zelqa_net::dns;
use zelqa_net::http::{Request, Response, ResponseParser, build_request};
use zelqa_net::tls::{Client as Tls, TlsError};

/// The languages of the one who reads, the best first.
const LANGUAGES: &str = "nb-NO,nb;q=0.9,no;q=0.8,nn;q=0.7,en;q=0.6";

pub use pool::Pool;
pub use url::Url;
pub use zelqa_net::tls::Anchor;

/// The roots a browser believes: Mozilla's list. Made anew at each call, so call once.
pub fn roots() -> &'static [Anchor<'static>] {
    let list = webpki_roots::TLS_SERVER_ROOTS
        .iter()
        // A root with limits on the names under it is left out: the limits are not read.
        .filter(|root| root.name_constraints.is_none())
        .map(|root| Anchor {
            subject: root.subject.as_ref(),
            spki: root.subject_public_key_info.as_ref(),
        });
    Vec::leak(list.collect())
}

/// The most redirects followed.
const MOST_HOPS: u32 = 8;
/// The most pieces of an answer taken in before the caller is heard again.
const MOST_READS: usize = 32;
/// How long one answer may take, redirects each having their own time.
const PATIENCE_MS: u64 = 30_000;
/// A fetch from which something still comes is waited for longer, but not for ever.
const LONGEST_MS: u64 = 180_000;
/// How often an unanswered question for a name is asked again.
const ASK_AGAIN_MS: u64 = 2_000;

/// What a call on the network gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Io<T> {
    Done(T),
    /// Not now: ask again.
    Wait,
    /// The other end has closed.
    Closed,
    Failed,
}

/// What the machine does for a fetch. No call here blocks.
pub trait Machine {
    fn open(&mut self, datagrams: bool) -> Option<u64>;
    /// Connects `fd`; asked again while it gives [`Io::Wait`].
    fn connect(&mut self, fd: u64, ip: [u8; 4], port: u16) -> Io<()>;
    fn send(&mut self, fd: u64, data: &[u8]) -> Io<usize>;
    fn receive(&mut self, fd: u64, into: &mut [u8]) -> Io<usize>;
    fn close(&mut self, fd: u64);
    /// The server that knows the addresses of names, when there is a network.
    fn name_server(&mut self) -> Option<[u8; 4]>;
    /// Milliseconds since some fixed time, only ever more.
    fn ticks(&mut self) -> u64;
    /// Seconds since 1970, for the validity of certificates.
    fn time(&mut self) -> u64;
    fn entropy(&mut self, into: &mut [u8]);
    /// The connections and names that are kept from one fetch to the next, if any are.
    fn pool(&mut self) -> Option<&mut Pool> {
        None
    }
}

/// Why nothing came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    BadAddress,
    NoNetwork,
    UnknownName,
    Unreachable,
    /// The secure connection could not be trusted or made.
    Tls(TlsError),
    BadAnswer,
    TooManyRedirects,
    TimedOut,
}

impl Error {
    /// What went wrong, said to the one who asked for the page.
    pub fn said(&self) -> String {
        // The number tells what the server would not have.
        match self {
            Error::Tls(TlsError::PeerAlert(70)) => {
                "tjeneren har ikke TLS 1.2 eller nyere, og er ikke \
                                                    trygg å snakke med (varsel 70)"
                    .to_string()
            }
            Error::Tls(TlsError::PeerAlert(n)) => {
                alloc::format!("tjeneren avslo den sikre forbindelsen (TLS, varsel {n})")
            }
            _ => self.plain().to_string(),
        }
    }

    fn plain(&self) -> &'static str {
        match self {
            Error::BadAddress => "adressen er ikke gyldig",
            Error::NoNetwork => "maskinen har ikke nett",
            Error::UnknownName => "navnet finnes ikke, eller navnetjeneren svarer ikke",
            Error::Unreachable => "tjeneren svarer ikke, eller brøt forbindelsen",
            Error::BadAnswer => "svaret kunne ikke leses, eller var større enn 24 MB",
            Error::TooManyRedirects => "siden sender videre uten ende",
            Error::TimedOut => "det tok for lang tid",
            Error::Tls(why) => match why {
                TlsError::Unsupported => "tjeneren krever en sikring ZELQA ikke har ennå (TLS)",
                TlsError::PeerAlert(_) => "tjeneren avslo den sikre forbindelsen (TLS)",
                TlsError::UnknownIssuer => "sertifikatet er ikke utstedt av noen ZELQA stoler på",
                TlsError::Expired => "sertifikatet er ikke gyldig nå; går klokken riktig?",
                TlsError::HostnameMismatch => "sertifikatet gjelder et annet navn",
                TlsError::BadCertificate => "sertifikatet kunne ikke leses",
                TlsError::BadSignature => "en signatur fra tjeneren stemte ikke",
                TlsError::TooLarge => {
                    "tjeneren sendte mer enn ZELQA tar imot i den sikre forbindelsen"
                }
                TlsError::BadHandshake | TlsError::BadRecord | TlsError::BadKeyExchange => {
                    "den sikre forbindelsen ble ikke forstått (TLS)"
                }
                TlsError::Decrypt | TlsError::Closed | TlsError::Incomplete | TlsError::Crypto => {
                    "den sikre forbindelsen brøt sammen (TLS)"
                }
            },
        }
    }
}

/// The answer, and the address it came from after any redirects.
#[derive(Debug, Clone)]
pub struct Page {
    pub address: Url,
    pub response: Response,
}

enum Stage {
    Start,
    Resolving { fd: u64, id: u16, asked: u64 },
    Connecting { fd: u64, ip: [u8; 4] },
    Talking(Box<Talk>),
    Over,
}

struct Talk {
    fd: u64,
    tls: Option<Tls>,
    /// Bytes waiting to be sent, and the request until TLS is ready for it.
    out: Vec<u8>,
    request: Vec<u8>,
    parser: ResponseParser,
    /// The connection has carried another answer before this one.
    again: bool,
}

impl core::fmt::Debug for Fetch {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Fetch({})", self.url.text())
    }
}

pub struct Fetch {
    url: Url,
    method: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    anchors: &'static [Anchor<'static>],
    cookies: Option<cookies::Cookies>,
    stage: Stage,
    /// No connection from before is to be tried: one was, and the server had closed it.
    anew: bool,
    hops: u32,
    deadline: u64,
    /// Past this it is given up, whatever still comes.
    last: u64,
}

fn address_of(host: &str) -> Option<[u8; 4]> {
    let mut parts = host.split('.');
    let mut ip = [0u8; 4];
    for byte in &mut ip {
        *byte = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(ip)
}

/// A socket. When there are no more, one that is only held for later is let go.
fn open(machine: &mut dyn Machine, datagrams: bool) -> Result<u64, Error> {
    loop {
        if let Some(fd) = machine.open(datagrams) {
            return Ok(fd);
        }
        if !pool::make_room(machine) {
            return Err(Error::NoNetwork);
        }
    }
}

impl Fetch {
    /// A fetch of `address` with `method`, trusting the roots of `anchors`.
    pub fn new(
        address: &str,
        method: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        anchors: &'static [Anchor<'static>],
    ) -> Result<Self, Error> {
        Ok(Fetch {
            url: Url::parse(address).ok_or(Error::BadAddress)?,
            method: method.to_string(),
            headers,
            body,
            anchors,
            cookies: None,
            stage: Stage::Start,
            anew: false,
            hops: 0,
            deadline: 0,
            last: 0,
        })
    }

    /// The same fetch, told and remembering what sites have had remembered, also of the
    /// servers that only send it on.
    #[must_use]
    pub fn knowing(mut self, cookies: Option<cookies::Cookies>) -> Self {
        self.cookies = cookies;
        self
    }

    /// Does what can be done now. `None` while the answer is still on its way.
    pub fn step(&mut self, machine: &mut dyn Machine) -> Option<Result<Page, Error>> {
        // Bounded, so that a fast server cannot keep the caller here.
        for _ in 0..32 {
            match self.advance(machine) {
                Ok(Some(Progress::Page(page))) => {
                    self.drop_connection(machine);
                    return Some(Ok(page));
                }
                Ok(Some(Progress::Moved)) => {}
                Ok(None) => {
                    if !matches!(self.stage, Stage::Start) && machine.ticks() > self.deadline {
                        self.drop_connection(machine);
                        return Some(Err(Error::TimedOut));
                    }
                    return None;
                }
                Err(why) => {
                    self.drop_connection(machine);
                    return Some(Err(why));
                }
            }
        }
        None
    }

    /// The address asked for now, after any sending on.
    pub fn address(&self) -> String {
        self.url.text()
    }

    /// How far the fetch has come, in hundredths, for a line that grows while it is
    /// waited for. A new address after being sent on starts it over.
    pub fn progress(&self) -> u8 {
        match &self.stage {
            Stage::Start => 5,
            Stage::Resolving { .. } => 10,
            Stage::Connecting { .. } => 20,
            Stage::Over => 100,
            Stage::Talking(talk) => {
                let (came, all) = talk.parser.progress();
                match (came, all) {
                    (0, _) => match talk.tls.as_ref().is_some_and(|t| !t.is_handshake_done()) {
                        true => 30,
                        false => 45,
                    },
                    // The body, by its length where that was said, and else by how
                    // much has come: ever nearer, never there.
                    (came, Some(all)) => 55 + (came as u64 * 44 / all.max(1) as u64) as u8,
                    (came, None) => 55 + (came as u64 * 40 / (came as u64 + 100_000)) as u8,
                }
            }
        }
    }

    /// Closes what is open; after this the fetch is over.
    pub fn drop_connection(&mut self, machine: &mut dyn Machine) {
        match core::mem::replace(&mut self.stage, Stage::Over) {
            Stage::Resolving { fd, .. } | Stage::Connecting { fd, .. } => machine.close(fd),
            Stage::Talking(talk) => machine.close(talk.fd),
            Stage::Start | Stage::Over => {}
        }
    }

    fn advance(&mut self, machine: &mut dyn Machine) -> Result<Option<Progress>, Error> {
        match &mut self.stage {
            Stage::Over => Ok(None),
            Stage::Start => {
                self.deadline = machine.ticks() + PATIENCE_MS;
                self.last = machine.ticks() + LONGEST_MS;
                if !self.anew
                    && self.may_be_repeated()
                    && let Some((fd, tls)) = pool::take(machine, &self.url)
                {
                    let talk = self.talk(machine, fd, tls, true)?;
                    self.stage = Stage::Talking(Box::new(talk));
                    return Ok(Some(Progress::Moved));
                }
                let now = machine.ticks();
                let known = machine.pool().and_then(|p| p.address(&self.url.host, now));
                if let Some(ip) = address_of(&self.url.host).or(known) {
                    let fd = open(machine, false)?;
                    self.stage = Stage::Connecting { fd, ip };
                } else {
                    let server = machine.name_server().ok_or(Error::NoNetwork)?;
                    let fd = open(machine, true)?;
                    let mut id = [0u8; 2];
                    machine.entropy(&mut id);
                    let id = u16::from_be_bytes(id);
                    if machine.connect(fd, server, 53) != Io::Done(()) {
                        machine.close(fd);
                        return Err(Error::NoNetwork);
                    }
                    self.stage = Stage::Resolving { fd, id, asked: 0 };
                }
                Ok(Some(Progress::Moved))
            }
            Stage::Resolving { fd, id, asked } => {
                let (fd, id) = (*fd, *id);
                let now = machine.ticks();
                if *asked == 0 || now >= *asked + ASK_AGAIN_MS {
                    let query = dns::build_query(id, &self.url.host, dns::TYPE_A)
                        .map_err(|_| Error::BadAddress)?;
                    if let Io::Done(_) = machine.send(fd, &query) {
                        *asked = now.max(1);
                    }
                }
                let mut buf = [0u8; 1500];
                let n = match machine.receive(fd, &mut buf) {
                    Io::Done(n) => n,
                    Io::Wait => return Ok(None),
                    Io::Closed | Io::Failed => return Err(Error::NoNetwork),
                };
                let answer = match dns::parse_response(&buf[..n], id) {
                    Ok(answer) => answer,
                    Err(dns::DnsError::Rcode(_)) => return Err(Error::UnknownName),
                    // What is not the answer to this question is passed over.
                    Err(_) => return Ok(None),
                };
                let ip = dns::first_a(&answer).ok_or(Error::UnknownName)?;
                machine.close(fd);
                self.stage = Stage::Over;
                if let Some(pool) = machine.pool() {
                    pool.remember(&self.url.host, ip.octets(), now);
                }
                let fd = open(machine, false)?;
                self.stage = Stage::Connecting {
                    fd,
                    ip: ip.octets(),
                };
                Ok(Some(Progress::Moved))
            }
            Stage::Connecting { fd, ip } => {
                let (fd, ip) = (*fd, *ip);
                match machine.connect(fd, ip, self.url.port) {
                    Io::Done(()) => {}
                    Io::Wait => return Ok(None),
                    Io::Closed | Io::Failed => {
                        // The name may have another address by now.
                        if let Some(pool) = machine.pool() {
                            pool.forget(&self.url.host);
                        }
                        return Err(Error::Unreachable);
                    }
                }
                let talk = self.talk(machine, fd, None, false)?;
                self.stage = Stage::Talking(Box::new(talk));
                Ok(Some(Progress::Moved))
            }
            Stage::Talking(talk) => {
                let before = talk.parser.progress().0;
                let pumped = pump(talk, machine);
                // One that had been idle may have been closed just as it was used again.
                if pumped.is_err() && talk.again && talk.parser.is_untouched() {
                    self.drop_connection(machine);
                    self.anew = true;
                    self.stage = Stage::Start;
                    return Ok(Some(Progress::Moved));
                }
                let Some(response) = pumped? else {
                    // A large page on a slow line is not given up while it comes.
                    if talk.parser.progress().0 > before {
                        self.deadline = self.last.min(machine.ticks() + PATIENCE_MS);
                    }
                    return Ok(None);
                };
                self.put_back(machine);
                self.answered(machine, response).map(Some)
            }
        }
    }

    /// Whether the request can be made twice with nothing done twice.
    fn may_be_repeated(&self) -> bool {
        self.body.is_empty() && matches!(self.method.as_str(), "GET" | "HEAD" | "OPTIONS")
    }

    /// Leaves the connection to the next fetch, when it is good for one more.
    fn put_back(&mut self, machine: &mut dyn Machine) {
        let Stage::Talking(talk) = &self.stage else {
            return;
        };
        let whole = talk.tls.as_ref().is_none_or(|tls| !tls.is_closed());
        if !whole || !talk.out.is_empty() || !talk.parser.is_reusable() || machine.pool().is_none()
        {
            return self.drop_connection(machine);
        }
        if let Stage::Talking(talk) = core::mem::replace(&mut self.stage, Stage::Over) {
            pool::put(machine, &self.url, talk.fd, talk.tls);
        }
    }

    /// Sets up the request over `fd`: over `tls` when it is there from before.
    fn talk(
        &mut self,
        machine: &mut dyn Machine,
        fd: u64,
        tls: Option<Tls>,
        again: bool,
    ) -> Result<Talk, Error> {
        let known = self.cookies.as_ref();
        let known = known.and_then(|c| c.header(&self.url, &self.method, machine.time()));
        let mut headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let has = |name: &str| self.headers.iter().any(|h| h.0.eq_ignore_ascii_case(name));
        if let Some(known) = known.as_deref().filter(|_| !has("cookie")) {
            headers.push(("Cookie", known));
        }
        if !has("accept-encoding") {
            headers.push(("Accept-Encoding", "gzip, br"));
        }
        headers.retain(|h| !h.0.eq_ignore_ascii_case("connection"));
        headers.push(("Connection", "keep-alive"));
        if !has("user-agent") {
            headers.push(("User-Agent", "ZELQA/1.0"));
        }
        // Pages are written in more than one language, and ask for the one to be used.
        if !has("accept-language") {
            headers.push(("Accept-Language", LANGUAGES));
        }
        if !has("accept") {
            headers.push(("Accept", "text/html,text/plain,*/*"));
        }
        // The builder leaves the port out for 80 only; 443 is as usual for HTTPS.
        let port = if self.url.secure && self.url.port == 443 {
            80
        } else {
            self.url.port
        };
        let request = build_request(&Request {
            method: &self.method,
            host: &self.url.host,
            port,
            path: &self.url.path,
            headers: &headers,
            body: &self.body,
        })
        .map_err(|_| Error::BadAddress)?;
        let mut talk = Talk {
            fd,
            tls: None,
            out: Vec::new(),
            request,
            parser: match self.method.as_str() {
                "HEAD" => ResponseParser::for_head(),
                _ => ResponseParser::new(),
            },
            again,
        };
        if let Some(mut tls) = tls {
            talk.out = tls.write_app(&talk.request).map_err(Error::Tls)?;
            talk.request.clear();
            talk.tls = Some(tls);
        } else if self.url.secure {
            let mut entropy = [0u8; 32];
            machine.entropy(&mut entropy);
            let mut tls = Tls::with_anchors(&self.url.host, self.anchors, machine.time(), &entropy)
                .map_err(Error::Tls)?;
            talk.out = tls.take_out();
            talk.tls = Some(tls);
        } else {
            talk.out = core::mem::take(&mut talk.request);
        }
        Ok(talk)
    }

    /// Takes a whole answer: a redirect is followed, anything else is the page.
    fn answered(
        &mut self,
        machine: &mut dyn Machine,
        mut response: Response,
    ) -> Result<Progress, Error> {
        self.anew = false;
        if let Some(cookies) = &self.cookies {
            cookies.take(&self.url, &response.headers, machine.time());
        }
        let to = response
            .headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("location"))
            .map(|h| h.1.clone());
        if let (301 | 302 | 303 | 307 | 308, Some(to)) = (response.status, to) {
            self.hops += 1;
            if self.hops > MOST_HOPS {
                return Err(Error::TooManyRedirects);
            }
            let next = self.url.join(&to).ok_or(Error::BadAnswer)?;
            // What was sent is not sent along to where the old answer points, unless the
            // server says the request is to be made again as it was.
            if !matches!(response.status, 307 | 308) {
                self.method = "GET".to_string();
                self.body.clear();
            }
            // Secrets meant for one host stay with it.
            if next.host != self.url.host || (self.url.secure && !next.secure) {
                self.headers.retain(|h| {
                    !h.0.eq_ignore_ascii_case("authorization")
                        && !h.0.eq_ignore_ascii_case("cookie")
                });
                if !self.body.is_empty() {
                    return Err(Error::BadAnswer);
                }
            }
            self.url = next;
            self.drop_connection(machine);
            self.stage = Stage::Start;
            return Ok(Progress::Moved);
        }
        packed::unpack(&mut response).ok_or(Error::BadAnswer)?;
        Ok(Progress::Page(Page {
            address: self.url.clone(),
            response,
        }))
    }
}

enum Progress {
    Moved,
    Page(Page),
}

/// Sends what waits and takes in what has come.
fn pump(talk: &mut Talk, machine: &mut dyn Machine) -> Result<Option<Response>, Error> {
    // Bounded: a server that never stops sending must not keep the clock from being read.
    for _ in 0..MOST_READS {
        while !talk.out.is_empty() {
            match machine.send(talk.fd, &talk.out) {
                Io::Done(n) if n > 0 => {
                    talk.out.drain(..n.min(talk.out.len()));
                }
                Io::Done(_) | Io::Wait => break,
                Io::Closed | Io::Failed => return Err(Error::Unreachable),
            }
        }
        let mut buf = [0u8; 4096];
        let n = match machine.receive(talk.fd, &mut buf) {
            Io::Done(n) if n > 0 => n,
            Io::Wait => return Ok(None),
            Io::Failed => return Err(Error::Unreachable),
            // The end of the connection ends a body that names no length. Over TLS it
            // is only believed after the server has said it is done: anyone can cut.
            Io::Done(_) | Io::Closed => {
                if talk.tls.as_ref().is_some_and(|t| !t.is_closed()) {
                    return Err(Error::BadAnswer);
                }
                return talk.parser.finish().map(Some).map_err(|_| Error::BadAnswer);
            }
        };
        let plain = match &mut talk.tls {
            Some(tls) => {
                let ready = tls.is_handshake_done();
                tls.feed(&buf[..n]).map_err(Error::Tls)?;
                talk.out.append(&mut tls.take_out());
                if !ready && tls.is_handshake_done() {
                    let request = core::mem::take(&mut talk.request);
                    talk.out
                        .append(&mut tls.write_app(&request).map_err(Error::Tls)?);
                }
                tls.take_app()
            }
            None => buf[..n].to_vec(),
        };
        if !plain.is_empty()
            && let Some(response) = talk.parser.feed(&plain).map_err(|_| Error::BadAnswer)?
        {
            return Ok(Some(response));
        }
        if talk.tls.as_ref().is_some_and(Tls::is_closed) {
            return talk.parser.finish().map(Some).map_err(|_| Error::BadAnswer);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod cookies_tests;
#[cfg(test)]
mod tests;
