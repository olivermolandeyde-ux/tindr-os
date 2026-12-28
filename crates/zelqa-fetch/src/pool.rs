// SPDX-License-Identifier: Apache-2.0
//! What one fetch leaves to the next: connections the server holds open, so that the many
//! parts of a page need not each set up their own, and the addresses of names.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use zelqa_net::tls::Client as Tls;

use crate::{Io, Machine, Url};

/// The most connections held, and for how long they are believed to be there still.
const MOST: usize = 8;
const IDLE_MS: u64 = 20_000;
/// The most names remembered, and for how long.
const MOST_NAMES: usize = 64;
const NAME_MS: u64 = 60_000;

struct Idle {
    host: String,
    port: u16,
    fd: u64,
    tls: Option<Tls>,
    since: u64,
}

/// Connections and names that are kept from one fetch to the next.
#[derive(Default)]
pub struct Pool {
    idle: Vec<Idle>,
    names: Vec<(String, [u8; 4], u64)>,
}

impl core::fmt::Debug for Pool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Pool({} idle, {} names)",
            self.idle.len(),
            self.names.len()
        )
    }
}

impl Pool {
    pub(crate) fn address(&self, host: &str, now: u64) -> Option<[u8; 4]> {
        let known = self.names.iter().find(|n| n.0 == host && n.2 > now);
        known.map(|n| n.1)
    }

    pub(crate) fn remember(&mut self, host: &str, ip: [u8; 4], now: u64) {
        self.forget(host);
        if self.names.len() >= MOST_NAMES {
            self.names.remove(0);
        }
        self.names.push((host.to_string(), ip, now + NAME_MS));
    }

    pub(crate) fn forget(&mut self, host: &str) {
        self.names.retain(|n| n.0 != host);
    }

    /// One to `url`'s server, and else one that has been left too long.
    fn next(&mut self, url: &Url, now: u64) -> Option<Idle> {
        let old = |i: &Idle| now > i.since + IDLE_MS;
        let fits =
            |i: &Idle| i.host == url.host && i.port == url.port && i.tls.is_some() == url.secure;
        let at = self.idle.iter().position(|i| old(i) || fits(i))?;
        Some(self.idle.remove(at))
    }
}

/// A connection to `url`'s server that is still there.
pub(crate) fn take(machine: &mut dyn Machine, url: &Url) -> Option<(u64, Option<Tls>)> {
    let now = machine.ticks();
    loop {
        let mut idle = machine.pool()?.next(url, now)?;
        if now <= idle.since + IDLE_MS && is_there(machine, &mut idle) {
            return Some((idle.fd, idle.tls));
        }
        machine.close(idle.fd);
    }
}

/// Whether the server still holds the connection. What it has sent since is about the
/// connection itself; an answer to nothing is no good sign.
fn is_there(machine: &mut dyn Machine, idle: &mut Idle) -> bool {
    let mut buf = [0u8; 2048];
    for _ in 0..8 {
        match (machine.receive(idle.fd, &mut buf), &mut idle.tls) {
            (Io::Wait, _) => return true,
            (Io::Done(n), Some(tls)) if n > 0 => {
                if tls.feed(&buf[..n]).is_err() || tls.is_closed() || !tls.take_app().is_empty() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    false
}

/// Leaves a connection for the next one to the same server.
pub(crate) fn put(machine: &mut dyn Machine, url: &Url, fd: u64, tls: Option<Tls>) {
    let since = machine.ticks();
    let over = match machine.pool() {
        Some(pool) => {
            pool.idle.push(Idle {
                host: url.host.clone(),
                port: url.port,
                fd,
                tls,
                since,
            });
            (pool.idle.len() > MOST).then(|| pool.idle.remove(0).fd)
        }
        None => Some(fd),
    };
    if let Some(fd) = over {
        machine.close(fd);
    }
}

/// Closes one that nobody uses, for a machine that has no more sockets to give.
pub(crate) fn make_room(machine: &mut dyn Machine) -> bool {
    let pool = machine.pool().filter(|p| !p.idle.is_empty());
    let Some(idle) = pool.map(|p| p.idle.remove(0)) else {
        return false;
    };
    machine.close(idle.fd);
    true
}
