// SPDX-License-Identifier: Apache-2.0
//! HTTP/1.1 client protocol logic.
//!
//! Two halves, both free of I/O: a request builder for `Host`, path, headers,
//! `Connection` and `Content-Length`, and a streaming response parser that
//! accepts arbitrary fragments, handles `Content-Length`, chunked transfer
//! encoding and connection-close bodies, and bounds every buffer so a hostile
//! server cannot exhaust memory.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::NetError;

/// Largest response header block (status line and headers) in bytes.
pub const MAX_HEADER_BYTES: usize = 128 * 1024;
/// Largest number of response header fields.
pub const MAX_HEADERS: usize = 128;
/// Largest response body kept in memory: the front pages of large sites are a few MB,
/// and photographs can be more.
pub const MAX_BODY_BYTES: usize = 24 * 1024 * 1024;

/// Errors from building a request or parsing a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpError {
    /// The status line is not `HTTP/1.x NNN reason`.
    BadStatus,
    /// A header line has no valid `name: value` shape or non-UTF-8 bytes.
    BadHeader,
    /// The response has more than [`MAX_HEADERS`] header fields.
    TooManyHeaders,
    /// The header block or a trailer exceeds [`MAX_HEADER_BYTES`].
    HeaderTooLarge,
    /// `Content-Length` is missing digits, too large, or contradictory.
    BadLength,
    /// A chunk-size line, chunk delimiter or trailer is malformed.
    BadChunk,
    /// The body exceeds [`MAX_BODY_BYTES`].
    TooLarge,
    /// The connection ended before the response was complete.
    Incomplete,
    /// The request method, host or path is not valid.
    BadRequest,
}

impl HttpError {
    /// A short English description, also used by `Display`.
    pub fn message(self) -> &'static str {
        match self {
            HttpError::BadStatus => "invalid HTTP status line",
            HttpError::BadHeader => "invalid HTTP header line",
            HttpError::TooManyHeaders => "too many HTTP headers",
            HttpError::HeaderTooLarge => "HTTP header block is too large",
            HttpError::BadLength => "invalid Content-Length header",
            HttpError::BadChunk => "invalid chunked body",
            HttpError::TooLarge => "HTTP body is too large",
            HttpError::Incomplete => "connection closed before the response was complete",
            HttpError::BadRequest => "invalid HTTP request",
        }
    }
}

impl core::fmt::Display for HttpError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.message())
    }
}

impl From<NetError> for HttpError {
    fn from(_: NetError) -> Self {
        HttpError::BadRequest
    }
}

/// A request to serialize for sending to a server.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// Method token, for example `GET` or `POST`.
    pub method: &'a str,
    /// Host name or address used in the `Host` header.
    pub host: &'a str,
    /// Port the connection targets; `80` omits the port from `Host`.
    pub port: u16,
    /// Request target, starting with `/`.
    pub path: &'a str,
    /// Additional headers as `(name, value)` pairs.
    pub headers: &'a [(&'a str, &'a str)],
    /// Request body bytes.
    pub body: &'a [u8],
}

fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?={} \t".contains(&b))
}

/// Formats the `Host` header value: IPv6 literals are bracketed, and non-default
/// ports are appended.
pub fn host_header(host: &str, port: u16) -> String {
    let mut out = String::new();
    if host.contains(':') && !host.starts_with('[') {
        out.push('[');
        out.push_str(host);
        out.push(']');
    } else {
        out.push_str(host);
    }
    if port != 80 {
        out.push(':');
        let mut buf = [0u8; 5];
        let mut n = 0usize;
        let mut v = port;
        if v == 0 {
            out.push('0');
        } else {
            while v > 0 {
                buf[n] = b'0' + (v % 10) as u8;
                n += 1;
                v /= 10;
            }
            while n > 0 {
                n -= 1;
                out.push(buf[n] as char);
            }
        }
    }
    out
}

/// Builds the full HTTP/1.1 request bytes. The builder adds `Host`,
/// `Connection: close` (unless the headers have a `Connection` of their own) and `Content-Length` (for bodies and for `POST`/`PUT`),
/// then appends the extra headers, a blank line and the body.
pub fn build_request(req: &Request<'_>) -> Result<Vec<u8>, HttpError> {
    if !is_token(req.method) {
        return Err(HttpError::BadRequest);
    }
    if req.host.is_empty() || req.host.bytes().any(|b| b <= b' ' || b == 0x7f) || req.port == 0 {
        return Err(HttpError::BadRequest);
    }
    let path = if req.path.is_empty() {
        "/"
    } else if req.path.starts_with('/') {
        req.path
    } else {
        return Err(HttpError::BadRequest);
    };
    if path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err(HttpError::BadRequest);
    }
    for (name, value) in req.headers {
        if !is_token(name) || value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
            return Err(HttpError::BadRequest);
        }
    }
    let mut out = Vec::with_capacity(128 + req.body.len());
    out.extend_from_slice(req.method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(path.as_bytes());
    out.extend_from_slice(b" HTTP/1.1\r\nHost: ");
    out.extend_from_slice(host_header(req.host, req.port).as_bytes());
    out.extend_from_slice(b"\r\n");
    let said = |h: &(&str, &str)| h.0.eq_ignore_ascii_case("connection");
    if !req.headers.iter().any(said) {
        out.extend_from_slice(b"Connection: close\r\n");
    }
    let wants_length = !req.body.is_empty() || req.method == "POST" || req.method == "PUT";
    if wants_length {
        out.extend_from_slice(b"Content-Length: ");
        let mut digits = [0u8; 20];
        let mut n = 0usize;
        let mut v = req.body.len();
        if v == 0 {
            digits[0] = b'0';
            n = 1;
        } else {
            while v > 0 {
                digits[n] = b'0' + (v % 10) as u8;
                n += 1;
                v /= 10;
            }
        }
        while n > 0 {
            n -= 1;
            out.push(digits[n]);
        }
        out.extend_from_slice(b"\r\n");
    }
    for (name, value) in req.headers {
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(req.body);
    Ok(out)
}

/// A parsed HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// Three-digit status code.
    pub status: u16,
    /// Reason phrase (may be empty).
    pub reason: String,
    /// Header fields in wire order, names kept as received.
    pub headers: Vec<(String, String)>,
    /// Decoded body.
    pub body: Vec<u8>,
}

/// Returns the value of the first header with `name`, compared
/// case-insensitively.
pub fn header<'a>(resp: &'a Response, name: &str) -> Option<&'a str> {
    resp.headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    None,
    Length(usize),
    Chunked,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chunk {
    Size,
    Data(usize),
    DataCrlf,
    Trailer,
}

/// Streaming HTTP/1.1 response parser. Feed it bytes as they arrive; it
/// returns the response as soon as the body is complete, or [`finish`] when
/// the peer closes a connection-delimited body.
///
/// [`finish`]: ResponseParser::finish
#[derive(Debug)]
pub struct ResponseParser {
    buf: Vec<u8>,
    head_done: bool,
    done: bool,
    head_only: bool,
    status: u16,
    reason: String,
    headers: Vec<(String, String)>,
    mode: Mode,
    body: Vec<u8>,
    chunk: Chunk,
    /// The server has not said that it closes after this.
    lasts: bool,
}

impl Default for ResponseParser {
    fn default() -> Self {
        Self::new()
    }
}

impl ResponseParser {
    /// Creates a parser for a response to a body-bearing method such as GET.
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            head_done: false,
            done: false,
            head_only: false,
            status: 0,
            reason: String::new(),
            headers: Vec::new(),
            mode: Mode::None,
            body: Vec::new(),
            chunk: Chunk::Size,
            lasts: false,
        }
    }

    /// Whether another request can be sent over the same connection: the whole answer
    /// has come and nothing after it, and the server means to go on.
    pub fn is_reusable(&self) -> bool {
        self.done && self.lasts && self.buf.is_empty() && self.mode != Mode::Close
    }

    /// Whether anything at all has come.
    pub fn is_untouched(&self) -> bool {
        !self.head_done && self.buf.is_empty()
    }

    /// Creates a parser for a response to `HEAD`: no body follows the headers.
    pub fn for_head() -> Self {
        let mut p = Self::new();
        p.head_only = true;
        p
    }

    /// Feeds received bytes. Returns `Ok(Some(response))` once the body is
    /// complete; later feeds after completion return `Ok(None)`.
    pub fn feed(&mut self, data: &[u8]) -> Result<Option<Response>, HttpError> {
        if self.done {
            return Ok(None);
        }
        if self.buf.len() + data.len() > MAX_HEADER_BYTES + MAX_BODY_BYTES + 4096 {
            return Err(HttpError::TooLarge);
        }
        self.buf.extend_from_slice(data);
        loop {
            if !self.head_done {
                let Some(end) = self.find_head() else {
                    if self.buf.len() > MAX_HEADER_BYTES {
                        return Err(HttpError::HeaderTooLarge);
                    }
                    return Ok(None);
                };
                if end > MAX_HEADER_BYTES {
                    return Err(HttpError::HeaderTooLarge);
                }
                let head = self.buf[..end].to_vec();
                self.parse_head(&head)?;
                self.buf.drain(..end + 4);
                if (100..200).contains(&self.status) && self.status != 101 {
                    // Informational response: discard it and parse the next head.
                    self.headers.clear();
                    self.head_done = false;
                    self.mode = Mode::None;
                    continue;
                }
                if self.head_only || self.status == 204 || self.status == 304 {
                    self.done = true;
                    return Ok(Some(self.take_response()));
                }
                match self.mode {
                    Mode::Close => {
                        if self.buf.len() > MAX_BODY_BYTES {
                            return Err(HttpError::TooLarge);
                        }
                        self.body.extend_from_slice(&self.buf);
                        self.buf.clear();
                        return Ok(None);
                    }
                    Mode::None => {
                        self.done = true;
                        return Ok(Some(self.take_response()));
                    }
                    _ => {}
                }
            }
            match self.mode {
                Mode::None => {
                    self.done = true;
                    return Ok(Some(self.take_response()));
                }
                Mode::Length(n) => {
                    if self.buf.len() < n {
                        return Ok(None);
                    }
                    self.body.extend_from_slice(&self.buf[..n]);
                    self.buf.drain(..n);
                    self.done = true;
                    return Ok(Some(self.take_response()));
                }
                Mode::Close => {
                    if self.body.len() + self.buf.len() > MAX_BODY_BYTES {
                        return Err(HttpError::TooLarge);
                    }
                    self.body.append(&mut self.buf);
                    return Ok(None);
                }
                Mode::Chunked => {
                    if self.step_chunks()? {
                        self.done = true;
                        return Ok(Some(self.take_response()));
                    }
                    return Ok(None);
                }
            }
        }
    }

    /// How much of the body has come, and how long it is where the server said.
    pub fn progress(&self) -> (usize, Option<usize>) {
        if !self.head_done {
            return (0, None);
        }
        let came = self.body.len() + self.buf.len();
        match self.mode {
            Mode::Length(all) => (came.min(all), Some(all)),
            _ => (came, None),
        }
    }

    /// Signals that the peer closed the connection. Only a close-delimited
    /// body can complete here; anything else is [`HttpError::Incomplete`].
    pub fn finish(&mut self) -> Result<Response, HttpError> {
        if self.done {
            return Err(HttpError::Incomplete);
        }
        if !self.head_done {
            return Err(HttpError::Incomplete);
        }
        if self.mode == Mode::Close {
            if self.body.len() + self.buf.len() > MAX_BODY_BYTES {
                return Err(HttpError::TooLarge);
            }
            self.body.append(&mut self.buf);
            self.done = true;
            return Ok(self.take_response());
        }
        Err(HttpError::Incomplete)
    }

    /// True once a complete response has been returned.
    pub fn is_done(&self) -> bool {
        self.done
    }

    fn take_response(&mut self) -> Response {
        Response {
            status: self.status,
            reason: core::mem::take(&mut self.reason),
            headers: core::mem::take(&mut self.headers),
            body: core::mem::take(&mut self.body),
        }
    }

    fn find_head(&self) -> Option<usize> {
        self.buf.windows(4).position(|w| w == b"\r\n\r\n")
    }

    fn parse_head(&mut self, head: &[u8]) -> Result<(), HttpError> {
        let text = core::str::from_utf8(head).map_err(|_| HttpError::BadStatus)?;
        let mut lines = text.split("\r\n");
        let status_line = lines.next().ok_or(HttpError::BadStatus)?;
        let mut parts = status_line.splitn(3, ' ');
        let version = parts.next().ok_or(HttpError::BadStatus)?;
        if version.len() != 8
            || !version.starts_with("HTTP/1.")
            || !matches!(version.as_bytes()[7], b'0' | b'1')
        {
            return Err(HttpError::BadStatus);
        }
        let code = parts.next().ok_or(HttpError::BadStatus)?;
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(HttpError::BadStatus);
        }
        let status: u16 = code.parse().map_err(|_| HttpError::BadStatus)?;
        if status < 100 {
            return Err(HttpError::BadStatus);
        }
        let reason = parts.next().unwrap_or("");
        if reason.bytes().any(|b| b == b'\r' || b == b'\n') {
            return Err(HttpError::BadStatus);
        }
        self.status = status;
        self.reason = reason.to_string();
        self.headers.clear();
        let mut content_length: Option<usize> = None;
        let mut chunked = false;
        self.lasts = version.ends_with('1');
        for line in lines {
            if line.is_empty() {
                continue;
            }
            let (name, value) = line.split_once(':').ok_or(HttpError::BadHeader)?;
            if !is_token(name) {
                return Err(HttpError::BadHeader);
            }
            let value = value.trim_matches(|c| c == ' ' || c == '\t');
            if self.headers.len() >= MAX_HEADERS {
                return Err(HttpError::TooManyHeaders);
            }
            if name.eq_ignore_ascii_case("content-length") {
                if value.is_empty()
                    || value.len() > 10
                    || !value.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(HttpError::BadLength);
                }
                let n: usize = value.parse().map_err(|_| HttpError::BadLength)?;
                if n > MAX_BODY_BYTES {
                    return Err(HttpError::TooLarge);
                }
                if content_length.is_some_and(|prev| prev != n) {
                    return Err(HttpError::BadLength);
                }
                content_length = Some(n);
            }
            if name.eq_ignore_ascii_case("connection") {
                let says = |what: &str| {
                    value
                        .split(',')
                        .any(|v| v.trim().eq_ignore_ascii_case(what))
                };
                self.lasts = !says("close") && (self.lasts || says("keep-alive"));
            }
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value
                    .split(',')
                    .any(|v| v.trim().eq_ignore_ascii_case("chunked"))
            {
                chunked = true;
            }
            self.headers.push((name.to_string(), value.to_string()));
        }
        self.mode = if chunked {
            Mode::Chunked
        } else if let Some(n) = content_length {
            Mode::Length(n)
        } else {
            Mode::Close
        };
        self.chunk = Chunk::Size;
        self.head_done = true;
        self.body.clear();
        Ok(())
    }

    fn step_chunks(&mut self) -> Result<bool, HttpError> {
        loop {
            match self.chunk {
                Chunk::Size => {
                    let Some(crlf) = self.buf.windows(2).position(|w| w == b"\r\n") else {
                        if self.buf.len() > 64 {
                            return Err(HttpError::BadChunk);
                        }
                        return Ok(false);
                    };
                    if crlf == 0 || crlf > 32 {
                        return Err(HttpError::BadChunk);
                    }
                    let line = &self.buf[..crlf];
                    let size_part = match line.iter().position(|&b| b == b';') {
                        Some(i) => &line[..i],
                        None => line,
                    };
                    let size_text =
                        core::str::from_utf8(size_part).map_err(|_| HttpError::BadChunk)?;
                    let size_text = size_text.trim();
                    if size_text.is_empty()
                        || size_text.len() > 8
                        || !size_text.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return Err(HttpError::BadChunk);
                    }
                    let size =
                        usize::from_str_radix(size_text, 16).map_err(|_| HttpError::BadChunk)?;
                    self.buf.drain(..crlf + 2);
                    if size == 0 {
                        self.chunk = Chunk::Trailer;
                    } else {
                        if self.body.len() + size > MAX_BODY_BYTES {
                            return Err(HttpError::TooLarge);
                        }
                        self.chunk = Chunk::Data(size);
                    }
                }
                Chunk::Data(remaining) => {
                    if remaining == 0 {
                        self.chunk = Chunk::DataCrlf;
                        continue;
                    }
                    if self.buf.is_empty() {
                        return Ok(false);
                    }
                    let n = remaining.min(self.buf.len());
                    self.body.extend_from_slice(&self.buf[..n]);
                    self.buf.drain(..n);
                    self.chunk = Chunk::Data(remaining - n);
                }
                Chunk::DataCrlf => {
                    if self.buf.len() < 2 {
                        if let Some(&b) = self.buf.first()
                            && b != b'\r'
                        {
                            return Err(HttpError::BadChunk);
                        }
                        return Ok(false);
                    }
                    if &self.buf[..2] != b"\r\n" {
                        return Err(HttpError::BadChunk);
                    }
                    self.buf.drain(..2);
                    self.chunk = Chunk::Size;
                }
                Chunk::Trailer => {
                    if self.buf.starts_with(b"\r\n") {
                        self.buf.drain(..2);
                        return Ok(true);
                    }
                    let Some(crlf) = self.buf.windows(2).position(|w| w == b"\r\n") else {
                        if self.buf.len() > MAX_HEADER_BYTES {
                            return Err(HttpError::HeaderTooLarge);
                        }
                        return Ok(false);
                    };
                    if crlf > MAX_HEADER_BYTES {
                        return Err(HttpError::HeaderTooLarge);
                    }
                    self.buf.drain(..crlf + 2);
                    if self.buf.len() > MAX_HEADER_BYTES {
                        return Err(HttpError::HeaderTooLarge);
                    }
                }
            }
        }
    }
}

/// Why a transport could not move bytes right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    /// No progress is possible until the peer or kernel makes progress.
    WouldBlock,
    /// The peer closed the connection.
    Closed,
    /// The socket or stream failed.
    Failed,
}

/// A byte-stream transport owned by the caller. Implementations map socket
/// syscalls (or an in-memory test pipe) onto these two non-blocking calls.
pub trait Transport {
    /// Accepts up to `data.len()` bytes and returns how many were consumed.
    fn send(&mut self, data: &[u8]) -> Result<usize, TransportError>;
    /// Copies up to `buf.len()` received bytes into `buf`.
    fn recv(&mut self, buf: &mut [u8]) -> Result<usize, TransportError>;
}

/// Errors from [`Client`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientError {
    /// The request was invalid or the response was malformed.
    Http(HttpError),
    /// The transport failed.
    Transport(TransportError),
    /// `poll` was called after the response was already returned.
    Done,
    /// The caller's wait budget ran out before a complete response arrived.
    Timeout,
}

impl ClientError {
    /// A short English description, also used by `Display`.
    pub fn message(self) -> &'static str {
        match self {
            ClientError::Http(e) => e.message(),
            ClientError::Transport(TransportError::WouldBlock) => "transport would block",
            ClientError::Transport(TransportError::Closed) => "transport closed",
            ClientError::Transport(TransportError::Failed) => "transport failed",
            ClientError::Done => "HTTP response already complete",
            ClientError::Timeout => "HTTP request timed out",
        }
    }
}

impl core::fmt::Display for ClientError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.message())
    }
}

impl From<HttpError> for ClientError {
    fn from(e: HttpError) -> Self {
        ClientError::Http(e)
    }
}

/// Sans-I/O HTTP/1.1 client: it serializes one [`Request`], sends it through a
/// non-blocking [`Transport`], and feeds every received chunk to a
/// [`ResponseParser`]. Call [`Client::poll`] repeatedly, or use
/// [`exchange`] to add a bounded wait loop.
#[derive(Debug)]
pub struct Client {
    request: Vec<u8>,
    sent: usize,
    parser: ResponseParser,
    done: bool,
}

impl Client {
    /// Builds the request bytes and prepares the response parser.
    pub fn new(req: &Request<'_>) -> Result<Self, HttpError> {
        Ok(Client {
            request: build_request(req)?,
            sent: 0,
            parser: ResponseParser::new(),
            done: false,
        })
    }

    /// The exact bytes this client sends on the wire.
    pub fn request(&self) -> &[u8] {
        &self.request
    }

    /// True once a response has been returned.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// True once every request byte has been accepted by the transport.
    pub fn is_request_sent(&self) -> bool {
        self.sent >= self.request.len()
    }

    /// Advances the exchange without blocking. `Ok(None)` means the transport
    /// would block or more bytes are needed; call again later.
    pub fn poll<T: Transport>(
        &mut self,
        transport: &mut T,
    ) -> Result<Option<Response>, ClientError> {
        if self.done {
            return Err(ClientError::Done);
        }
        while self.sent < self.request.len() {
            match transport.send(&self.request[self.sent..]) {
                Ok(0) => return Err(ClientError::Transport(TransportError::Closed)),
                Ok(n) => {
                    let left = self.request.len() - self.sent;
                    self.sent += n.min(left);
                }
                Err(TransportError::WouldBlock) => return Ok(None),
                Err(e) => return Err(ClientError::Transport(e)),
            }
        }
        let mut buf = [0u8; 2048];
        match transport.recv(&mut buf) {
            Ok(0) => match self.parser.finish() {
                Ok(resp) => {
                    self.done = true;
                    Ok(Some(resp))
                }
                Err(e) => Err(ClientError::Http(e)),
            },
            Ok(n) => {
                let n = n.min(buf.len());
                match self.parser.feed(&buf[..n])? {
                    Some(resp) => {
                        self.done = true;
                        Ok(Some(resp))
                    }
                    None => Ok(None),
                }
            }
            Err(TransportError::Closed) => match self.parser.finish() {
                Ok(resp) => {
                    self.done = true;
                    Ok(Some(resp))
                }
                Err(e) => Err(ClientError::Http(e)),
            },
            Err(TransportError::WouldBlock) => Ok(None),
            Err(e) => Err(ClientError::Transport(e)),
        }
    }
}

/// Runs one request to completion, calling `wait` when the transport would
/// block. Fails with [`ClientError::Timeout`] after `max_waits` idle polls.
pub fn exchange<T: Transport>(
    req: &Request<'_>,
    transport: &mut T,
    max_waits: u32,
    mut wait: impl FnMut(),
) -> Result<Response, ClientError> {
    let mut client = Client::new(req)?;
    let mut waits = 0u32;
    loop {
        match client.poll(transport)? {
            Some(resp) => return Ok(resp),
            None => {
                waits = waits.saturating_add(1);
                if waits > max_waits {
                    return Err(ClientError::Timeout);
                }
                wait();
            }
        }
    }
}
