// SPDX-License-Identifier: Apache-2.0
//! Host-side test servers for the M13 network QEMU tests.
//!
//! The guest reaches these servers through QEMU user networking at 10.0.2.2.
//! DNS listens on UDP 5353 and answers `zelqa.test` with 10.0.2.2 (and
//! NXDOMAIN for other names). The HTTP server listens on TCP 8080 and serves
//! a plain body, a chunked body, a close-delimited body, an echo endpoint and
//! a 404. Every server runs on a background thread and stops when its guard is
//! dropped, so all outcomes clean up.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

pub struct TestServers {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Drop for TestServers {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

/// Starts the host servers a QEMU test needs.
pub fn start_for(test: &str) -> Result<TestServers, String> {
    let mut servers = TestServers {
        stop: Arc::new(AtomicBool::new(false)),
        threads: Vec::new(),
    };
    match test {
        "net-dns" => {
            let sock = UdpSocket::bind("127.0.0.1:5353")
                .map_err(|e| format!("bind DNS test server on 5353: {e}"))?;
            sock.set_nonblocking(true)
                .map_err(|e| format!("set DNS socket non-blocking: {e}"))?;
            let stop = servers.stop.clone();
            servers
                .threads
                .push(std::thread::spawn(move || dns_loop(sock, stop)));
        }
        "net-http" | "app-nett" => {
            let listener = TcpListener::bind("127.0.0.1:8080")
                .map_err(|e| format!("bind HTTP test server on 8080: {e}"))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| format!("set HTTP listener non-blocking: {e}"))?;
            let stop = servers.stop.clone();
            servers
                .threads
                .push(std::thread::spawn(move || http_loop(listener, stop)));
        }
        "net-tls" => {
            let listener = TcpListener::bind("127.0.0.1:8443")
                .map_err(|e| format!("bind TLS test server on 8443: {e}"))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| format!("set TLS listener non-blocking: {e}"))?;
            let stop = servers.stop.clone();
            servers
                .threads
                .push(std::thread::spawn(move || tls_loop(listener, stop)));
        }
        "net-stress" => {
            let listener = TcpListener::bind("127.0.0.1:8081")
                .map_err(|e| format!("bind stress test server on 8081: {e}"))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| format!("set stress listener non-blocking: {e}"))?;
            let stop = servers.stop.clone();
            servers
                .threads
                .push(std::thread::spawn(move || stress_loop(listener, stop)));
        }
        _ => {}
    }
    Ok(servers)
}

fn dns_loop(sock: UdpSocket, stop: Arc<AtomicBool>) {
    let mut buf = [0u8; 512];
    while !stop.load(Ordering::SeqCst) {
        match sock.recv_from(&mut buf) {
            Ok((n, peer)) => {
                if let Some(reply) = dns_reply(&buf[..n]) {
                    let _ = sock.send_to(&reply, peer);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// Builds a DNS answer for one query: A 10.0.2.2 for `zelqa.test`, NXDOMAIN
/// for any other name, NOERROR with no answers for other record types.
fn dns_reply(query: &[u8]) -> Option<Vec<u8>> {
    if query.len() < 12 {
        return None;
    }
    let qdcount = u16::from_be_bytes([query[4], query[5]]);
    if qdcount != 1 {
        return None;
    }
    let mut pos = 12usize;
    let mut labels: Vec<String> = Vec::new();
    loop {
        let len = *query.get(pos)? as usize;
        if len == 0 {
            pos += 1;
            break;
        }
        if len > 63 || len & 0xc0 != 0 {
            return None;
        }
        let end = pos.checked_add(1 + len)?;
        let label = query.get(pos + 1..end)?;
        labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
        pos = end;
    }
    let question_end = pos.checked_add(4)?;
    if question_end > query.len() {
        return None;
    }
    let qtype = u16::from_be_bytes([query[pos], query[pos + 1]]);
    let qclass = u16::from_be_bytes([query[pos + 2], query[pos + 3]]);
    let name = labels.join(".");
    let known = name == "zelqa.test" && qclass == 1;
    let rcode: u16 = if known { 0 } else { 3 };
    let answer = known && qtype == 1;
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&query[0..2]);
    out.extend_from_slice(&(0x8180u16 | rcode).to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&u16::from(answer).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&query[12..question_end]);
    if answer {
        out.extend_from_slice(&[0xc0, 0x0c]);
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&60u32.to_be_bytes());
        out.extend_from_slice(&4u16.to_be_bytes());
        out.extend_from_slice(&[10, 0, 2, 2]);
    }
    Some(out)
}

fn http_loop(listener: TcpListener, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = serve_http(stream);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

fn serve_http(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut req = Vec::new();
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        req.extend_from_slice(&chunk[..n]);
        if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if req.len() > 16 * 1024 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&req[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let mut content_length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().unwrap_or(0).min(1024 * 1024);
        }
    }
    while req.len() < head_end + content_length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        req.extend_from_slice(&chunk[..n]);
    }
    let body_in = &req[head_end..req.len().min(head_end + content_length)];
    let response = match (method, path) {
        ("GET", "/hello") => simple_response("200 OK", "hello from zelqa\n"),
        ("GET", "/side") => file("text/html; charset=utf-8", &large_side()),
        ("GET", "/side.css") => file("text/css", include_bytes!("../testdata/side.css")),
        ("GET", "/side.woff2") => file("font/woff2", include_bytes!("../testdata/side.woff2")),
        ("GET", "/side.png") => file("image/png", include_bytes!("../testdata/side.png")),
        ("GET", "/chunked") => {
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nA\r\nchunk-one-\r\nA\r\nchunk-two\n\r\n0\r\n\r\n"
                .to_vec()
        }
        ("GET", "/close") => {
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nclose-delimited-body\n"
                .to_vec()
        }
        ("POST", "/echo") => {
            let mut out = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body_in.len()
            )
            .into_bytes();
            out.extend_from_slice(body_in);
            out
        }
        _ => simple_response("404 Not Found", "not found\n"),
    };
    stream.write_all(&response)?;
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Ok(())
}

/// The test page made as large as large pages are, with what is not shown: it must
/// come through and be read, and look as it did.
fn large_side() -> Vec<u8> {
    let page = include_str!("../testdata/side.html");
    let line = format!("<p>{}</p>\n", "Rad som ikke vises. ".repeat(10));
    let hidden = format!(
        "<div style=\"display:none\">\n{}</div>\n</body>",
        line.repeat(5 * 1024 * 1024 / line.len())
    );
    assert!(page.contains("</body>"));
    page.replacen("</body>", &hidden, 1).into_bytes()
}

/// A file of the test page.
fn file(kind: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// Bytes the stress server sends for a `D` request and expects for a `U` request.
pub const STRESS_DOWNLOAD_BYTES: usize = 256 * 1024;
pub const STRESS_UPLOAD_BYTES: usize = 128 * 1024;

fn stress_pattern(index: usize) -> u8 {
    let i = index as u32;
    ((i.wrapping_mul(131).wrapping_add(i >> 7)) & 0xff) as u8
}

fn stress_loop(listener: TcpListener, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = serve_stress(stream);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// One byte selects the direction: `D` downloads a pattern, `U` uploads and
/// verifies it, answering `ok\n` or `bad\n`.
fn serve_stress(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut cmd = [0u8; 1];
    stream.read_exact(&mut cmd)?;
    match cmd[0] {
        b'D' => {
            let mut chunk = vec![0u8; 8192];
            let mut sent = 0usize;
            while sent < STRESS_DOWNLOAD_BYTES {
                let n = (STRESS_DOWNLOAD_BYTES - sent).min(chunk.len());
                for (j, byte) in chunk[..n].iter_mut().enumerate() {
                    *byte = stress_pattern(sent + j);
                }
                stream.write_all(&chunk[..n])?;
                sent += n;
            }
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = stream.flush();
        }
        b'U' => {
            let mut buf = [0u8; 4096];
            let mut got = 0usize;
            let mut ok = true;
            while got < STRESS_UPLOAD_BYTES {
                let n = stream.read(&mut buf)?;
                if n == 0 {
                    ok = false;
                    break;
                }
                for (j, byte) in buf[..n].iter().enumerate() {
                    if *byte != stress_pattern(got + j) {
                        ok = false;
                    }
                }
                got += n;
            }
            stream.write_all(if ok { b"ok\n" } else { b"bad\n" })?;
        }
        _ => {}
    }
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Ok(())
}

/// TLS 1.3 test server certificate and PKCS#8 key (test-only, generated with
/// OpenSSL; recorded in docs/third-party.md).
const TLS_CERT: &[u8] = include_bytes!("../testdata/tls-cert.der");
const TLS_KEY: &[u8] = include_bytes!("../testdata/tls-key.der");

#[allow(deprecated)]
fn tls_server_config() -> Arc<rustls::ServerConfig> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let cert = CertificateDer::from(TLS_CERT.to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(TLS_KEY.to_vec()));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3 supported")
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .expect("test certificate and key");
    Arc::new(config)
}

fn tls_loop(listener: TcpListener, stop: Arc<AtomicBool>) {
    let config = tls_server_config();
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = serve_tls(stream, config.clone());
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// Serves one HTTPS request over TLS 1.3. A client that rejects the certificate
/// closes the connection before sending a request; that is not an error here.
fn serve_tls(mut stream: TcpStream, config: Arc<rustls::ServerConfig>) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut conn = match rustls::ServerConnection::new(config) {
        Ok(c) => c,
        Err(_) => return Ok(()),
    };
    let mut tls = rustls::Stream::new(&mut conn, &mut stream);
    let mut req = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        match tls.read(&mut chunk) {
            Ok(0) | Err(_) => return Ok(()),
            Ok(n) => {
                req.extend_from_slice(&chunk[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
                if req.len() > 8192 {
                    return Ok(());
                }
            }
        }
    }
    let (status, body): (&str, &[u8]) = if req.starts_with(b"GET /hello HTTP/1.1\r\n") {
        ("200 OK", b"hello over tls\n")
    } else {
        ("404 Not Found", b"not found\n")
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    tls.write_all(head.as_bytes())?;
    tls.write_all(body)?;
    tls.flush()?;
    tls.conn.send_close_notify();
    let _ = tls.flush();
    Ok(())
}

fn simple_response(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}
