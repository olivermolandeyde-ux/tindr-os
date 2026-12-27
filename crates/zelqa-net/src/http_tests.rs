// SPDX-License-Identifier: Apache-2.0
//! Host tests for the HTTP/1.1 client logic.

use alloc::vec::Vec;
use std::format;
use std::vec;

use crate::http::{
    self, Client, ClientError, HttpError, MAX_BODY_BYTES, MAX_HEADER_BYTES, MAX_HEADERS, Request,
    ResponseParser, Transport, TransportError,
};
use crate::tests::Rng;

fn parse_all(bytes: &[u8]) -> Result<http::Response, HttpError> {
    let mut p = ResponseParser::new();
    if let Some(r) = p.feed(bytes)? {
        return Ok(r);
    }
    p.finish()
}

#[test]
fn http_request_building() {
    let get = Request {
        method: "GET",
        host: "example.test",
        port: 80,
        path: "/hello?name=zelqa",
        headers: &[("Accept", "text/plain"), ("X-Test", "1")],
        body: &[],
    };
    let out = http::build_request(&get).unwrap();
    let text = core::str::from_utf8(&out).unwrap();
    assert_eq!(
        text,
        "GET /hello?name=zelqa HTTP/1.1\r\n\
         Host: example.test\r\n\
         Connection: close\r\n\
         Accept: text/plain\r\n\
         X-Test: 1\r\n\
         \r\n"
    );

    // A non-default port appears in Host, and a POST body gets Content-Length.
    let post = Request {
        method: "POST",
        host: "127.0.0.1",
        port: 8080,
        path: "/submit",
        headers: &[],
        body: b"abc",
    };
    let out = http::build_request(&post).unwrap();
    let text = core::str::from_utf8(&out).unwrap();
    assert!(text.starts_with("POST /submit HTTP/1.1\r\nHost: 127.0.0.1:8080\r\n"));
    assert!(text.contains("\r\nContent-Length: 3\r\n\r\nabc"));
    // An empty POST still has Content-Length: 0.
    let empty_post = Request {
        method: "POST",
        host: "example.test",
        port: 80,
        path: "/",
        headers: &[],
        body: &[],
    };
    let built = http::build_request(&empty_post).unwrap();
    let text = core::str::from_utf8(&built).unwrap();
    assert!(text.contains("\r\nContent-Length: 0\r\n"));
    // An empty path defaults to "/".
    let root = Request {
        method: "GET",
        host: "example.test",
        port: 80,
        path: "",
        headers: &[],
        body: &[],
    };
    assert!(
        core::str::from_utf8(&http::build_request(&root).unwrap())
            .unwrap()
            .starts_with("GET / HTTP/1.1\r\n")
    );
    // IPv6 literals are bracketed in Host.
    assert_eq!(http::host_header("::1", 80), "[::1]");
    assert_eq!(http::host_header("::1", 8443), "[::1]:8443");
    assert_eq!(http::host_header("[::1]", 443), "[::1]:443");
    assert_eq!(
        http::host_header("example.test", 65535),
        "example.test:65535"
    );

    // Invalid inputs are rejected instead of producing a broken request.
    let bad = [
        Request {
            method: "GE T",
            host: "example.test",
            port: 80,
            path: "/",
            headers: &[],
            body: &[],
        },
        Request {
            method: "",
            host: "example.test",
            port: 80,
            path: "/",
            headers: &[],
            body: &[],
        },
        Request {
            method: "GET",
            host: "",
            port: 80,
            path: "/",
            headers: &[],
            body: &[],
        },
        Request {
            method: "GET",
            host: "bad host",
            port: 80,
            path: "/",
            headers: &[],
            body: &[],
        },
        Request {
            method: "GET",
            host: "example.test",
            port: 0,
            path: "/",
            headers: &[],
            body: &[],
        },
        Request {
            method: "GET",
            host: "example.test",
            port: 80,
            path: "relative",
            headers: &[],
            body: &[],
        },
        Request {
            method: "GET",
            host: "example.test",
            port: 80,
            path: "/a b",
            headers: &[],
            body: &[],
        },
        Request {
            method: "GET",
            host: "example.test",
            port: 80,
            path: "/",
            headers: &[("Bad Name", "x")],
            body: &[],
        },
        Request {
            method: "GET",
            host: "example.test",
            port: 80,
            path: "/",
            headers: &[("X", "a\r\nInjected: 1")],
            body: &[],
        },
    ];
    for req in &bad {
        assert_eq!(http::build_request(req).unwrap_err(), HttpError::BadRequest);
    }
}

#[test]
fn http_content_length_response_and_fragmentation() {
    let wire =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 11\r\n\r\nhello world";
    let resp = parse_all(wire).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.reason, "OK");
    assert_eq!(resp.body, b"hello world");
    assert_eq!(http::header(&resp, "content-type"), Some("text/plain"));
    assert_eq!(http::header(&resp, "CONTENT-LENGTH"), Some("11"));
    assert_eq!(http::header(&resp, "missing"), None);

    // Feeding one byte at a time produces the same result.
    let mut p = ResponseParser::new();
    let mut got = None;
    for (i, b) in wire.iter().enumerate() {
        if let Some(r) = p.feed(&[*b]).unwrap() {
            assert_eq!(i, wire.len() - 1);
            got = Some(r);
        }
    }
    let resp = got.unwrap();
    assert_eq!(resp.body, b"hello world");
    assert!(p.is_done());
    assert_eq!(p.feed(b"extra").unwrap(), None);

    // Empty body with Content-Length: 0.
    let resp = parse_all(b"HTTP/1.0 201 Created\r\nContent-Length: 0\r\n\r\n").unwrap();
    assert_eq!(resp.status, 201);
    assert_eq!(resp.reason, "Created");
    assert!(resp.body.is_empty());

    // Extra header spacing and multiple headers.
    let resp = parse_all(
        b"HTTP/1.1 404 Not Found\r\nX-A:   spaced value\t\r\nX-B: 2\r\nX-C: 3\r\nContent-Length: 2\r\n\r\nno",
    )
    .unwrap();
    assert_eq!(resp.status, 404);
    assert_eq!(http::header(&resp, "x-a"), Some("spaced value"));
    assert_eq!(resp.headers.len(), 4);
    assert_eq!(resp.body, b"no");
}

#[test]
fn http_chunked_response_with_extensions_and_trailers() {
    let wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\nContent-Type: application/octet-stream\r\n\r\n\
        5;ext=1\r\nhello\r\n\
        1\r\n \r\n\
        6\r\nworld!\r\n\
        0\r\nX-Trailer: yes\r\n\r\n";
    let resp = parse_all(wire).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, b"hello world!");
    assert_eq!(http::header(&resp, "transfer-encoding"), Some("Chunked"));

    // Byte-wise feeding across every boundary.
    let mut p = ResponseParser::new();
    let mut got = None;
    for b in wire.iter() {
        if let Some(r) = p.feed(&[*b]).unwrap() {
            assert!(got.is_none(), "parser returned twice");
            got = Some(r);
        }
    }
    assert_eq!(got.unwrap().body, b"hello world!");

    // A zero chunk with no trailer is complete right after its CRLF.
    let resp =
        parse_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n").unwrap();
    assert!(resp.body.is_empty());
    // Uppercase hex sizes work.
    let resp = parse_all(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nA\r\n0123456789\r\n0\r\n\r\n",
    )
    .unwrap();
    assert_eq!(resp.body, b"0123456789");
    // Transfer-Encoding with a chunked token in a list.
    let resp = parse_all(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, CHUNKED\r\n\r\n2\r\nhi\r\n0\r\n\r\n",
    )
    .unwrap();
    assert_eq!(resp.body, b"hi");
}

#[test]
fn http_close_delimited_and_bodyless_responses() {
    let mut p = ResponseParser::new();
    assert_eq!(
        p.feed(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\npart one ")
            .unwrap(),
        None
    );
    assert_eq!(p.feed(b"part two").unwrap(), None);
    let resp = p.finish().unwrap();
    assert_eq!(resp.body, b"part one part two");

    // HEAD and no-body status codes complete at the end of the headers.
    let mut head = ResponseParser::for_head();
    let resp = head
        .feed(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\n")
        .unwrap()
        .unwrap();
    assert!(resp.body.is_empty());
    for wire in [
        &b"HTTP/1.1 204 No Content\r\n\r\n"[..],
        &b"HTTP/1.1 304 Not Modified\r\nETag: x\r\n\r\n"[..],
    ] {
        let resp = parse_all(wire).unwrap();
        assert!(resp.body.is_empty());
    }

    // 100 Continue is skipped and the real response is returned.
    let resp =
        parse_all(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone")
            .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, b"done");

    // An empty reason phrase is allowed.
    let resp = parse_all(b"HTTP/1.1 200\r\nContent-Length: 0\r\n\r\n").unwrap();
    assert_eq!(resp.reason, "");
}

#[test]
fn http_errors_are_reported() {
    // Status line problems.
    for wire in [
        &b"NOTHTTP 200 OK\r\n\r\n"[..],
        &b"HTTP/2.0 200 OK\r\n\r\n"[..],
        &b"HTTP/1.1 20 OK\r\n\r\n"[..],
        &b"HTTP/1.1 abc OK\r\n\r\n"[..],
        &b"HTTP/1.1 099 Low\r\n\r\n"[..],
        &b"HTTP/1.1\r\n\r\n"[..],
    ] {
        let mut p = ResponseParser::new();
        assert_eq!(p.feed(wire), Err(HttpError::BadStatus));
    }
    // Header problems.
    let too_many = {
        let mut wire = Vec::from(&b"HTTP/1.1 200 OK\r\n"[..]);
        for i in 0..=MAX_HEADERS {
            wire.extend_from_slice(format!("X-{i}: v\r\n").as_bytes());
        }
        wire.extend_from_slice(b"Content-Length: 0\r\n\r\n");
        wire
    };
    let mut p = ResponseParser::new();
    assert_eq!(p.feed(&too_many), Err(HttpError::TooManyHeaders));

    for wire in [
        &b"HTTP/1.1 200 OK\r\nNoColon\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nBad Name: v\r\n\r\n"[..],
    ] {
        let mut p = ResponseParser::new();
        assert_eq!(p.feed(wire), Err(HttpError::BadHeader));
    }
    for wire in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: \r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 1x\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\n"[..],
    ] {
        let mut p = ResponseParser::new();
        assert_eq!(p.feed(wire), Err(HttpError::BadLength));
    }
    // A header block without its terminator overflows the cap.
    let mut p = ResponseParser::new();
    let mut long = Vec::from(&b"HTTP/1.1 200 OK\r\nProcess: "[..]);
    long.resize(MAX_HEADER_BYTES + 100, b'a');
    assert_eq!(p.feed(&long), Err(HttpError::HeaderTooLarge));
    let mut p = ResponseParser::new();
    assert_eq!(
        p.feed(&vec![b'a'; MAX_HEADER_BYTES + 10]),
        Err(HttpError::HeaderTooLarge)
    );

    // Chunked problems.
    for wire in [
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabXX"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabX"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1000000000000\r\n"[..],
    ] {
        let mut p = ResponseParser::new();
        assert!(matches!(p.feed(wire), Err(HttpError::BadChunk)));
    }
    // A chunk that would overflow the body cap.
    let mut p = ResponseParser::new();
    let big = MAX_BODY_BYTES + 1;
    let wire = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        big
    );
    assert_eq!(p.feed(wire.as_bytes()), Err(HttpError::TooLarge));

    // Content-Length beyond the cap is refused.
    let mut p = ResponseParser::new();
    let wire = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        MAX_BODY_BYTES + 1
    );
    assert_eq!(p.feed(wire.as_bytes()), Err(HttpError::TooLarge));

    // Closing before the declared body is complete is Incomplete.
    let mut p = ResponseParser::new();
    assert_eq!(
        p.feed(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nab")
            .unwrap(),
        None
    );
    assert_eq!(p.finish(), Err(HttpError::Incomplete));
    // Closing before the headers end is Incomplete.
    let mut p = ResponseParser::new();
    assert_eq!(p.feed(b"HTTP/1.1 200 OK\r\n").unwrap(), None);
    assert_eq!(p.finish(), Err(HttpError::Incomplete));
}

#[test]
fn http_client_exchange_fragmented_chunked_and_close() {
    struct Pipe {
        rx: Vec<u8>,
        pos: usize,
        tx: Vec<u8>,
        send_step: usize,
        recv_step: usize,
        waits: u32,
        closed: bool,
    }
    impl Pipe {
        fn new(response: &[u8]) -> Self {
            Pipe {
                rx: response.to_vec(),
                pos: 0,
                tx: Vec::new(),
                send_step: 3,
                recv_step: 5,
                waits: 0,
                closed: false,
            }
        }
    }
    impl Transport for Pipe {
        fn send(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            if self.waits.is_multiple_of(2) {
                self.waits += 1;
                return Err(TransportError::WouldBlock);
            }
            let n = data.len().min(self.send_step);
            self.tx.extend_from_slice(&data[..n]);
            Ok(n)
        }
        fn recv(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
            if self.waits.is_multiple_of(3) {
                self.waits += 1;
                return Err(TransportError::WouldBlock);
            }
            if self.closed || self.pos >= self.rx.len() {
                return Err(TransportError::Closed);
            }
            let n = buf.len().min(self.recv_step).min(self.rx.len() - self.pos);
            buf[..n].copy_from_slice(&self.rx[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    // Content-Length response with partial sends, partial receives and WouldBlock.
    let req = Request {
        method: "GET",
        host: "zelqa.test",
        port: 8080,
        path: "/hello",
        headers: &[],
        body: &[],
    };
    let wire = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello world";
    let mut pipe = Pipe::new(wire);
    let mut client = Client::new(&req).unwrap();
    let mut waits = 0u32;
    let resp = loop {
        match client.poll(&mut pipe).unwrap() {
            Some(r) => break r,
            None => {
                waits += 1;
                assert!(waits < 1000, "client did not finish");
            }
        }
    };
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, b"hello world");
    assert!(client.is_done());
    assert_eq!(client.poll(&mut pipe), Err(ClientError::Done));
    assert_eq!(
        core::str::from_utf8(&pipe.tx).unwrap(),
        "GET /hello HTTP/1.1\r\nHost: zelqa.test:8080\r\nConnection: close\r\n\r\n"
    );

    // POST with chunked response and trailers.
    let post = Request {
        method: "POST",
        host: "zelqa.test",
        port: 8080,
        path: "/echo",
        headers: &[("X-Test", "1")],
        body: b"zelqa-body",
    };
    let wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\nX-T: 1\r\n\r\n";
    let mut pipe = Pipe::new(wire);
    let resp = http::exchange(&post, &mut pipe, 10_000, || {}).unwrap();
    assert_eq!(resp.body, b"hello world");
    let sent = core::str::from_utf8(&pipe.tx).unwrap();
    assert!(sent.contains("Content-Length: 10\r\n"));
    assert!(sent.contains("X-Test: 1\r\n\r\nzelqa-body"));

    // Connection-close body completes when the transport reports Closed or 0.
    let wire = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nclose-body";
    let mut pipe = Pipe::new(wire);
    let resp = http::exchange(&req, &mut pipe, 10_000, || {}).unwrap();
    assert_eq!(resp.body, b"close-body");
    // A zero-byte recv is also a clean close.
    struct Zero(Pipe);
    impl Transport for Zero {
        fn send(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            self.0.send(data)
        }
        fn recv(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
            if self.0.pos >= self.0.rx.len() {
                return Ok(0);
            }
            self.0.recv(buf)
        }
    }
    let mut zero = Zero(Pipe::new(wire));
    let resp = http::exchange(&req, &mut zero, 10_000, || {}).unwrap();
    assert_eq!(resp.body, b"close-body");

    // A closed connection before a Content-Length body is complete is Incomplete.
    let mut pipe = Pipe::new(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nab");
    assert_eq!(
        http::exchange(&req, &mut pipe, 10_000, || {}),
        Err(ClientError::Http(HttpError::Incomplete))
    );

    // A silent transport times out instead of looping forever.
    struct Silent;
    impl Transport for Silent {
        fn send(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            Ok(data.len())
        }
        fn recv(&mut self, _buf: &mut [u8]) -> Result<usize, TransportError> {
            Err(TransportError::WouldBlock)
        }
    }
    let mut waits = 0;
    let err = http::exchange(&req, &mut Silent, 3, || waits += 1).unwrap_err();
    assert_eq!(err, ClientError::Timeout);
    assert_eq!(waits, 3);

    // Invalid requests fail before touching the transport.
    let bad = Request {
        method: "GE T",
        host: "zelqa.test",
        port: 80,
        path: "/",
        headers: &[],
        body: &[],
    };
    assert_eq!(Client::new(&bad).unwrap_err(), HttpError::BadRequest);
}

#[test]
fn http_client_fuzz_never_panics() {
    struct Chaos {
        rx: Vec<u8>,
        pos: usize,
        rng: Rng,
    }
    impl Transport for Chaos {
        fn send(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            match self.rng.below(4) {
                0 => Err(TransportError::WouldBlock),
                1 => Err(TransportError::Failed),
                2 => Ok(data.len().min(1 + self.rng.below(8))),
                _ => Ok(data.len()),
            }
        }
        fn recv(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
            match self.rng.below(5) {
                0 => Err(TransportError::WouldBlock),
                1 if self.pos >= self.rx.len() => Err(TransportError::Closed),
                _ => {
                    if self.pos >= self.rx.len() {
                        return Ok(0);
                    }
                    let n = buf
                        .len()
                        .min(1 + self.rng.below(9))
                        .min(self.rx.len() - self.pos);
                    buf[..n].copy_from_slice(&self.rx[self.pos..self.pos + n]);
                    self.pos += n;
                    Ok(n)
                }
            }
        }
    }
    let req = Request {
        method: "GET",
        host: "zelqa.test",
        port: 80,
        path: "/fuzz",
        headers: &[],
        body: &[],
    };
    let seed = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nDATA\r\n0\r\n\r\n";
    let mut rng = Rng::new(0x4854_5450_434c_4945);
    for _ in 0..1500 {
        let mut data = seed.to_vec();
        if rng.below(2) == 0 {
            let i = rng.below(data.len());
            data[i] ^= 1 << rng.below(8);
        }
        let mut chaos = Chaos {
            rx: data,
            pos: 0,
            rng: Rng::new(rng.next()),
        };
        let mut client = Client::new(&req).unwrap();
        for _ in 0..200 {
            match client.poll(&mut chaos) {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => {}
            }
        }
    }
}

#[test]
fn http_fuzz_parser_never_panics() {
    let mut rng = Rng::new(0x4854_5450_4655_5a5a);
    for _ in 0..4000 {
        let n = rng.below(160);
        let bytes = rng.bytes(n);
        let mut p = ResponseParser::new();
        let _ = p.feed(&bytes);
        let _ = p.finish();
    }
    // Mutate a valid chunked response and feed it in random pieces.
    let seed = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nX-A: b\r\n\r\n4;q=1\r\nDATA\r\n0\r\n\r\n";
    for _ in 0..3000 {
        let mut data = seed.to_vec();
        let flips = 1 + rng.below(5);
        for _ in 0..flips {
            let i = rng.below(data.len());
            data[i] ^= 1 << rng.below(8);
        }
        let mut p = ResponseParser::new();
        let mut at = 0usize;
        while at < data.len() {
            let step = 1 + rng.below(12);
            let end = (at + step).min(data.len());
            if p.feed(&data[at..end]).is_err() {
                break;
            }
            if p.is_done() {
                break;
            }
            at = end;
        }
        let _ = p.finish();
    }
}

#[test]
fn a_large_body_is_taken_and_says_how_far_it_has_come() {
    // Larger than the limit used to be.
    let size = 6 * 1024 * 1024;
    let mut p = ResponseParser::new();
    assert_eq!(p.progress(), (0, None));
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n");
    assert_eq!(p.feed(head.as_bytes()), Ok(None));
    assert_eq!(p.feed(&vec![b'a'; 1000]), Ok(None));
    assert_eq!(p.progress(), (1000, Some(size)));
    let done = p
        .feed(&vec![b'a'; size - 1000])
        .unwrap()
        .expect("all of it");
    assert_eq!(done.body.len(), size);
    // Without a length it says how much has come, and no more.
    let mut p = ResponseParser::new();
    assert_eq!(
        p.feed(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nabc"),
        Ok(None)
    );
    assert_eq!(p.progress(), (3, None));
}
