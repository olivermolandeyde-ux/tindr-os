// SPDX-License-Identifier: Apache-2.0
//! M13 network acceptance test program.
//!
//! Mode comes in `a0`: 1 = DHCPv4, 2 = DNS against the host test server on
//! port 5353, 3 = HTTP/1.1 against the host test server on port 8080. Each
//! mode first waits for the kernel stack's DHCPv4 lease, runs its checks over
//! the socket syscalls and prints `net-<mode>-ok` on the serial console.
#![no_std]
#![no_main]

use zelqa_net::dns::{self, DnsError};
use zelqa_net::http::{self, Request, Response, ResponseParser};
use zelqa_net::addr::Ipv4Addr;
use zelqa_rt::ERR_AGAIN;

const HOST_IP: u32 = 0x0a00_0202; // 10.0.2.2, the host behind QEMU user networking.
const DNS_PORT: u16 = 5353;
const HTTP_PORT: u16 = 8080;
const MAX_TRIES: u64 = 400_000;

fn report_bad(what: &str) -> ! {
    match what {
        "dhcp" => zelqa_rt::say("net-dhcp-bad\n"),
        "dns" => zelqa_rt::say("net-dns-bad\n"),
        "http" => zelqa_rt::say("net-http-bad\n"),
        _ => zelqa_rt::say("net-mode-bad\n"),
    }
    loop {
        zelqa_rt::yield_now();
    }
}

fn report_ok(what: &str) -> ! {
    match what {
        "dhcp" => zelqa_rt::say("net-dhcp-ok\n"),
        "dns" => zelqa_rt::say("net-dns-ok\n"),
        "http" => zelqa_rt::say("net-http-ok\n"),
        _ => zelqa_rt::say("net-mode-ok\n"),
    }
    loop {
        zelqa_rt::yield_now();
    }
}

fn is_error(rc: u64) -> bool {
    rc >= u64::MAX - 64 && rc != ERR_AGAIN
}

/// Waits for a DHCPv4 lease from the kernel stack.
fn wait_config() -> [u8; 16] {
    let mut info = [0u8; 16];
    let mut tries = 0u64;
    loop {
        if zelqa_rt::net_info(&mut info) == 0 {
            return info;
        }
        tries += 1;
        if tries > MAX_TRIES {
            report_bad("dhcp");
        }
        zelqa_rt::yield_now();
    }
}

fn config_valid(info: &[u8; 16]) -> bool {
    let ip = &info[0..4];
    let mask = &info[4..8];
    let router = &info[8..12];
    ip != [0, 0, 0, 0] && mask != [0, 0, 0, 0] && router != [0, 0, 0, 0]
}

fn test_dhcp() -> ! {
    let _info = wait_config();
    let mut info = [0u8; 16];
    if zelqa_rt::net_info(&mut info) != 0 || !config_valid(&info) {
        report_bad("dhcp");
    }
    report_ok("dhcp");
}

fn send_all(fd: u64, data: &[u8]) -> Result<(), ()> {
    let mut sent = 0usize;
    let mut tries = 0u64;
    while sent < data.len() {
        let rc = zelqa_rt::sock_send(fd, &data[sent..]);
        if rc == ERR_AGAIN {
            tries += 1;
            if tries > MAX_TRIES {
                return Err(());
            }
            zelqa_rt::yield_now();
            continue;
        }
        if rc == 0 || is_error(rc) {
            return Err(());
        }
        sent += rc as usize;
        tries = 0;
    }
    Ok(())
}

fn dns_exchange(fd: u64, id: u16, name: &str) -> Result<([u8; 512], usize), ()> {
    let query = dns::build_query(id, name, dns::TYPE_A).map_err(|_| ())?;
    send_all(fd, &query)?;
    let mut buf = [0u8; 512];
    let mut tries = 0u64;
    loop {
        let rc = zelqa_rt::sock_recv(fd, &mut buf);
        if rc == ERR_AGAIN {
            tries += 1;
            if tries > MAX_TRIES {
                return Err(());
            }
            zelqa_rt::yield_now();
            continue;
        }
        if rc == 0 || is_error(rc) {
            return Err(());
        }
        return Ok((buf, rc as usize));
    }
}

fn test_dns() -> ! {
    let info = wait_config();
    if !config_valid(&info) {
        report_bad("dns");
    }
    let fd = zelqa_rt::sock_open(0);
    if is_error(fd) {
        report_bad("dns");
    }
    if zelqa_rt::sock_bind(fd, 0) != 0 {
        report_bad("dns");
    }
    if zelqa_rt::sock_connect(fd, HOST_IP, DNS_PORT) != 0 {
        report_bad("dns");
    }
    // Positive answer: zelqa.test resolves to the host 10.0.2.2.
    let (buf, n) = match dns_exchange(fd, 0x1234, "zelqa.test") {
        Ok(v) => v,
        Err(_) => report_bad("dns"),
    };
    let resp = match dns::parse_response(&buf[..n], 0x1234) {
        Ok(r) => r,
        Err(_) => report_bad("dns"),
    };
    if dns::first_a(&resp) != Some(Ipv4Addr::new(10, 0, 2, 2)) {
        report_bad("dns");
    }
    // Negative answer: an unknown name gets NXDOMAIN (RCODE 3).
    let (buf, n) = match dns_exchange(fd, 0x1235, "missing.zelqa.test") {
        Ok(v) => v,
        Err(_) => report_bad("dns"),
    };
    match dns::parse_response(&buf[..n], 0x1235) {
        Err(DnsError::Rcode(3)) => {}
        _ => report_bad("dns"),
    }
    // A wrong transaction id must be rejected without touching the answer.
    if !matches!(
        dns::parse_response(&buf[..n], 0x9999),
        Err(DnsError::WrongId)
    ) {
        report_bad("dns");
    }
    let _ = zelqa_rt::sock_close(fd);
    report_ok("dns");
}

fn connect_tcp(port: u16) -> Result<u64, ()> {
    let fd = zelqa_rt::sock_open(1);
    if is_error(fd) {
        return Err(());
    }
    if zelqa_rt::sock_connect(fd, HOST_IP, port) != 0 {
        let _ = zelqa_rt::sock_close(fd);
        return Err(());
    }
    let mut tries = 0u64;
    loop {
        let bits = zelqa_rt::sock_poll(fd);
        if is_error(bits) {
            let _ = zelqa_rt::sock_close(fd);
            return Err(());
        }
        if bits & 8 != 0 {
            let _ = zelqa_rt::sock_close(fd);
            return Err(());
        }
        if bits & 2 != 0 {
            return Ok(fd);
        }
        tries += 1;
        if tries > MAX_TRIES {
            let _ = zelqa_rt::sock_close(fd);
            return Err(());
        }
        zelqa_rt::yield_now();
    }
}

fn http_request(method: &str, path: &str, body: &[u8]) -> Result<Response, ()> {
    let fd = connect_tcp(HTTP_PORT)?;
    let req = Request {
        method,
        host: "zelqa.test",
        port: HTTP_PORT,
        path,
        headers: &[("Accept", "*/*")],
        body,
    };
    let bytes = match http::build_request(&req) {
        Ok(b) => b,
        Err(_) => {
            let _ = zelqa_rt::sock_close(fd);
            return Err(());
        }
    };
    if send_all(fd, &bytes).is_err() {
        let _ = zelqa_rt::sock_close(fd);
        return Err(());
    }
    let mut parser = ResponseParser::new();
    let mut buf = [0u8; 4096];
    let mut tries = 0u64;
    loop {
        let rc = zelqa_rt::sock_recv(fd, &mut buf);
        if rc == ERR_AGAIN {
            tries += 1;
            if tries > MAX_TRIES {
                let _ = zelqa_rt::sock_close(fd);
                return Err(());
            }
            zelqa_rt::yield_now();
            continue;
        }
        if rc == 0 {
            let r = parser.finish().map_err(|_| ());
            let _ = zelqa_rt::sock_close(fd);
            return r;
        }
        if is_error(rc) {
            let _ = zelqa_rt::sock_close(fd);
            return Err(());
        }
        tries = 0;
        match parser.feed(&buf[..rc as usize]) {
            Ok(Some(r)) => {
                let _ = zelqa_rt::sock_close(fd);
                return Ok(r);
            }
            Ok(None) => {}
            Err(_) => {
                let _ = zelqa_rt::sock_close(fd);
                return Err(());
            }
        }
    }
}

fn test_http() -> ! {
    let info = wait_config();
    if !config_valid(&info) {
        report_bad("http");
    }
    let hello = match http_request("GET", "/hello", &[]) {
        Ok(r) => r,
        Err(_) => report_bad("http"),
    };
    if hello.status != 200 || hello.body != b"hello from zelqa\n" {
        report_bad("http");
    }
    let chunked = match http_request("GET", "/chunked", &[]) {
        Ok(r) => r,
        Err(_) => report_bad("http"),
    };
    if chunked.status != 200 || chunked.body != b"chunk-one-chunk-two\n" {
        report_bad("http");
    }
    let closed = match http_request("GET", "/close", &[]) {
        Ok(r) => r,
        Err(_) => report_bad("http"),
    };
    if closed.status != 200 || closed.body != b"close-delimited-body\n" {
        report_bad("http");
    }
    let echo = match http_request("POST", "/echo", b"zelqa-body") {
        Ok(r) => r,
        Err(_) => report_bad("http"),
    };
    if echo.status != 200 || echo.body != b"zelqa-body" {
        report_bad("http");
    }
    let missing = match http_request("GET", "/missing", &[]) {
        Ok(r) => r,
        Err(_) => report_bad("http"),
    };
    if missing.status != 404 || http::header(&missing, "content-length") != Some("10") {
        report_bad("http");
    }
    report_ok("http");
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    match a0 {
        1 => test_dhcp(),
        2 => test_dns(),
        3 => test_http(),
        _ => report_bad("mode"),
    }
}
