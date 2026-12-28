// SPDX-License-Identifier: Apache-2.0
//! The web for an app that may use it: what `zelqa_fetch` needs from the machine, and the
//! fetches under way. Only the Task the display lets reach the network gets a socket.

use alloc::vec::Vec;
use zelqa_fetch::{Anchor, Fetch, Io, Machine, Pool};
use zelqa_rt::{
    ERR_AGAIN, SYS_RANDOM, clock, net_info, sock_close, sock_connect, sock_open, sock_poll,
    sock_recv, sock_send, syscall, uptime_ns,
};
use zelqa_varde::{WebAnswer, WebRequest};

fn failed(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

/// Sockets, names, clocks and random bytes. A socket that has not been told to connect
/// says it is ready all the same, so those that have are remembered.
struct Sockets<'a> {
    connecting: &'a mut Vec<u64>,
    pool: &'a mut Pool,
}

fn moved(rc: u64) -> Io<usize> {
    match rc {
        ERR_AGAIN => Io::Wait,
        0 => Io::Closed,
        rc if failed(rc) => Io::Failed,
        rc => Io::Done(rc as usize),
    }
}

impl Machine for Sockets<'_> {
    fn open(&mut self, datagrams: bool) -> Option<u64> {
        Some(sock_open(u64::from(!datagrams))).filter(|&fd| !failed(fd))
    }
    fn connect(&mut self, fd: u64, ip: [u8; 4], port: u16) -> Io<()> {
        if !self.connecting.contains(&fd) {
            if sock_connect(fd, u32::from_be_bytes(ip), port) != 0 {
                return Io::Failed;
            }
            self.connecting.push(fd);
        }
        match sock_poll(fd) {
            state if failed(state) || state & 8 != 0 => Io::Failed,
            // Writable: the connection is there.
            state if state & 2 != 0 => Io::Done(()),
            _ => Io::Wait,
        }
    }
    fn send(&mut self, fd: u64, data: &[u8]) -> Io<usize> {
        moved(sock_send(fd, data))
    }
    fn receive(&mut self, fd: u64, into: &mut [u8]) -> Io<usize> {
        moved(sock_recv(fd, into))
    }
    fn close(&mut self, fd: u64) {
        self.connecting.retain(|&c| c != fd);
        let _ = sock_close(fd);
    }
    fn pool(&mut self) -> Option<&mut Pool> {
        Some(self.pool)
    }
    fn name_server(&mut self) -> Option<[u8; 4]> {
        let mut info = [0u8; 16];
        if net_info(&mut info) != 0 {
            return None;
        }
        let server = [info[12], info[13], info[14], info[15]];
        (server != [0; 4]).then_some(server)
    }
    fn ticks(&mut self) -> u64 {
        uptime_ns() / 1_000_000
    }
    fn time(&mut self) -> u64 {
        clock().unwrap_or(0)
    }
    fn entropy(&mut self, into: &mut [u8]) {
        let _ = syscall(
            SYS_RANDOM,
            into.as_mut_ptr() as u64,
            into.len() as u64,
            0,
            0,
        );
    }
}

/// The fetches an app has under way.
#[derive(Default)]
pub struct Web {
    roots: Option<&'static [Anchor<'static>]>,
    under_way: Vec<(u32, Fetch)>,
    connecting: Vec<u64>,
    pool: Pool,
    last: u32,
}

impl Web {
    pub fn fetch(&mut self, request: WebRequest) -> Option<u32> {
        let roots = *self.roots.get_or_insert_with(zelqa_fetch::roots);
        let fetch = Fetch::new(
            &request.url,
            &request.method,
            request.headers,
            request.body,
            roots,
        )
        .ok()?
        .knowing(request.cookies);
        self.last += 1;
        self.under_way.push((self.last, fetch));
        Some(self.last)
    }

    /// Gives up a fetch and closes what it holds open.
    pub fn cancel(&mut self, number: u32) {
        if let Some(at) = self.under_way.iter().position(|f| f.0 == number) {
            let mut sockets = Sockets {
                connecting: &mut self.connecting,
                pool: &mut self.pool,
            };
            self.under_way.remove(at).1.drop_connection(&mut sockets);
        }
    }

    pub fn progress(&self, number: u32) -> u8 {
        let found = self.under_way.iter().find(|f| f.0 == number);
        found.map_or(0, |f| f.1.progress())
    }

    pub fn fetched(&mut self, number: u32) -> Option<Result<WebAnswer, ()>> {
        let at = self.under_way.iter().position(|f| f.0 == number)?;
        let mut sockets = Sockets {
            connecting: &mut self.connecting,
            pool: &mut self.pool,
        };
        let done = self.under_way[at].1.step(&mut sockets)?;
        let asked = self.under_way[at].1.address();
        self.under_way.remove(at);
        Some(match done {
            Ok(page) => Ok(WebAnswer {
                status: page.response.status,
                url: page.address.text(),
                headers: page.response.headers,
                body: page.response.body,
            }),
            // No status a server can give: nothing came, and the body says why.
            Err(why) => {
                zelqa_rt::say(&alloc::format!("app: fetch failed: {why:?}\n"));
                Ok(WebAnswer {
                    status: 0,
                    url: asked,
                    headers: Vec::new(),
                    body: why.said().into_bytes(),
                })
            }
        })
    }
}
