// SPDX-License-Identifier: Apache-2.0
//! `zelqa-fetch` on an ordinary server: its machine made of the standard library's
//! sockets. Addresses inside the server's own networks are never connected to, so that a
//! link or a redirect cannot make Surfy read what is only meant for the server.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zelqa_fetch::{Anchor, Error, Fetch, Io, Machine, Page};

/// The name Surfy gives when it asks, so that a site can see and refuse it.
pub const AGENT: &str = "Surfy/1.0 (+small search engine; obeys robots.txt)";

enum Socket {
    Fresh(bool),
    Stream(TcpStream),
    Datagrams(UdpSocket),
}

struct Std {
    sockets: HashMap<u64, Socket>,
    next: u64,
    start: Instant,
    name_server: Option<[u8; 4]>,
    /// Whether addresses of the server's own networks may be reached; only for tests.
    local: bool,
}

/// An address that is on the server itself or its private networks.
pub fn is_inside(ip: [u8; 4]) -> bool {
    let ip = Ipv4Addr::from(ip);
    let shared = ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]);
    // 168.63.129.16 is how a machine in Azure speaks to its platform.
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || shared
        || ip == Ipv4Addr::new(168, 63, 129, 16)
}

fn name_server() -> Option<[u8; 4]> {
    let text = std::fs::read_to_string("/etc/resolv.conf").ok()?;
    text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("nameserver")?;
        rest.trim().parse::<Ipv4Addr>().ok().map(|ip| ip.octets())
    })
}

impl Machine for Std {
    fn open(&mut self, datagrams: bool) -> Option<u64> {
        self.next += 1;
        self.sockets.insert(self.next, Socket::Fresh(datagrams));
        Some(self.next)
    }

    fn connect(&mut self, fd: u64, ip: [u8; 4], port: u16) -> Io<()> {
        let to = SocketAddr::from((ip, port));
        let Some(Socket::Fresh(datagrams)) = self.sockets.get(&fd) else {
            return Io::Failed;
        };
        let socket = if *datagrams {
            // Only the name server is spoken to with datagrams, and it may be inside.
            UdpSocket::bind("0.0.0.0:0").and_then(|s| {
                s.connect(to)?;
                s.set_nonblocking(true)?;
                Ok(Socket::Datagrams(s))
            })
        } else {
            if is_inside(ip) && !self.local {
                return Io::Failed;
            }
            TcpStream::connect_timeout(&to, Duration::from_secs(10)).and_then(|s| {
                s.set_nonblocking(true)?;
                Ok(Socket::Stream(s))
            })
        };
        match socket {
            Ok(socket) => {
                self.sockets.insert(fd, socket);
                Io::Done(())
            }
            Err(_) => Io::Failed,
        }
    }

    fn send(&mut self, fd: u64, data: &[u8]) -> Io<usize> {
        let sent = match self.sockets.get_mut(&fd) {
            Some(Socket::Stream(s)) => s.write(data),
            Some(Socket::Datagrams(s)) => s.send(data),
            _ => return Io::Failed,
        };
        match sent {
            Ok(n) => Io::Done(n),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Io::Wait,
            Err(_) => Io::Failed,
        }
    }

    fn receive(&mut self, fd: u64, into: &mut [u8]) -> Io<usize> {
        let got = match self.sockets.get_mut(&fd) {
            Some(Socket::Stream(s)) => s.read(into),
            Some(Socket::Datagrams(s)) => s.recv(into),
            _ => return Io::Failed,
        };
        match got {
            Ok(0) => Io::Closed,
            Ok(n) => Io::Done(n),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Io::Wait,
            Err(_) => Io::Failed,
        }
    }

    fn close(&mut self, fd: u64) {
        self.sockets.remove(&fd);
    }

    fn name_server(&mut self) -> Option<[u8; 4]> {
        self.name_server
    }

    fn ticks(&mut self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn time(&mut self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    fn entropy(&mut self, into: &mut [u8]) {
        // Without randomness no secure connection may be made: better to stop.
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(into))
            .expect("the system's randomness");
    }
}

/// Fetches pages, one at a time.
#[allow(missing_debug_implementations)]
pub struct Web {
    machine: Std,
    anchors: &'static [Anchor<'static>],
}

impl Web {
    /// `local` lets it reach the server's own networks, which only tests need.
    pub fn new(local: bool) -> Self {
        Web {
            machine: Std {
                sockets: HashMap::new(),
                next: 0,
                start: Instant::now(),
                name_server: name_server(),
                local,
            },
            anchors: zelqa_fetch::roots(),
        }
    }

    pub fn get(&mut self, address: &str) -> Result<Page, Error> {
        let headers = vec![("User-Agent".to_string(), AGENT.to_string())];
        let mut fetch = Fetch::new(address, "GET", headers, Vec::new(), self.anchors)?;
        loop {
            if let Some(answer) = fetch.step(&mut self.machine) {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}
