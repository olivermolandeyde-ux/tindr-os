// SPDX-License-Identifier: Apache-2.0
//! A small socket table over UDP and TCP for one Task.
//!
//! The table is sans-I/O: users call [`SocketTable::tick`] with the current
//! time, feed received IP packets to [`SocketTable::on_packet`], transmit the
//! packets returned by [`SocketTable::take_packets`], and drive sockets with
//! `bind`, `connect`, `send`, `recv`, `close` and `poll`. Every buffer has a
//! fixed bound so a misbehaving peer cannot exhaust memory.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::addr::{IpAddr, SocketAddr};
use crate::tcp::{self, State as TcpState, TcpConnection};
use crate::{NetError, ipv4, ipv6, udp};

/// Maximum sockets per table (Task).
pub const MAX_SOCKETS: usize = 16;
/// Maximum queued UDP datagrams per UDP socket.
pub const MAX_DGRAMS: usize = 8;
/// Maximum payload bytes kept in one UDP datagram.
pub const MAX_DGRAM_LEN: usize = 2048;
/// Maximum IP packets buffered for transmission.
pub const MAX_PENDING: usize = 128;
/// First ephemeral port.
pub const EPHEMERAL_START: u16 = 49152;
/// Receive window advertised by TCP sockets in a table.
pub const TCP_WINDOW: u16 = 32_768;

/// The socket kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketKind {
    Udp,
    Tcp,
}

/// A Task-owned socket handle (index into the table slot array).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handle(pub u32);

/// Poll result bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PollEvents(pub u8);

impl PollEvents {
    pub const READABLE: u8 = 1;
    pub const WRITABLE: u8 = 2;
    pub const HANGUP: u8 = 4;
    pub const ERROR: u8 = 8;

    pub fn contains(self, bits: u8) -> bool {
        self.0 & bits == bits
    }
}

/// Socket errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SockError {
    /// No free handle in the table.
    TooMany,
    /// The handle is not open.
    BadHandle,
    /// Wrong socket kind or an invalid argument.
    BadArg,
    /// The port is already bound.
    AddrInUse,
    /// `send` on an unconnected UDP socket.
    NotConnected,
    /// No data is available right now.
    WouldBlock,
    /// The connection is closed.
    Closed,
    /// The peer reset the connection or the connection failed.
    Refused,
    /// The operation needs a network address the socket does not have.
    Net(NetError),
}

impl From<NetError> for SockError {
    fn from(e: NetError) -> Self {
        SockError::Net(e)
    }
}

#[derive(Debug)]
struct Datagram {
    src: SocketAddr,
    payload: Vec<u8>,
}

#[derive(Debug)]
enum Inner {
    Udp {
        bound: Option<u16>,
        peer: Option<SocketAddr>,
        queue: VecDeque<Datagram>,
    },
    Tcp {
        local_port: u16,
        conn: Option<TcpConnection>,
        error: Option<SockError>,
        closing: bool,
    },
}

#[derive(Debug)]
struct Socket {
    inner: Inner,
    /// Set once the application called close on a TCP socket.
    closed_by_app: bool,
}

/// The socket table for one Task.
#[derive(Debug)]
pub struct SocketTable {
    local_ip: IpAddr,
    sockets: Vec<Option<Socket>>,
    pending: VecDeque<Vec<u8>>,
    now_ms: u64,
    next_ephemeral: u16,
    isn: u32,
    ip_id: u16,
    /// Packets dropped because the transmit queue was full.
    pub dropped_tx: u64,
    /// Packets that failed to parse or were not for a socket.
    pub dropped_rx: u64,
}

impl SocketTable {
    /// Creates an empty table bound to `local_ip`, with a deterministic
    /// initial sequence number stream seeded by `seed`.
    pub fn new(local_ip: IpAddr, seed: u32) -> Self {
        let mut sockets = Vec::with_capacity(MAX_SOCKETS);
        for _ in 0..MAX_SOCKETS {
            sockets.push(None);
        }
        let seed = seed.rotate_left(13) ^ 0x9e37_79b9;
        SocketTable {
            local_ip,
            sockets,
            pending: VecDeque::new(),
            now_ms: 0,
            next_ephemeral: EPHEMERAL_START.wrapping_add((seed & 0x0fff) as u16),
            isn: seed.max(1),
            ip_id: 1,
            dropped_tx: 0,
            dropped_rx: 0,
        }
    }

    fn socket(&self, h: Handle) -> Result<&Socket, SockError> {
        self.sockets
            .get(h.0 as usize)
            .and_then(|s| s.as_ref())
            .ok_or(SockError::BadHandle)
    }

    fn socket_mut(&mut self, h: Handle) -> Result<&mut Socket, SockError> {
        self.sockets
            .get_mut(h.0 as usize)
            .and_then(|s| s.as_mut())
            .ok_or(SockError::BadHandle)
    }

    /// Opens a socket and returns its handle.
    pub fn open(&mut self, kind: SocketKind) -> Result<Handle, SockError> {
        let slot = self
            .sockets
            .iter_mut()
            .position(|s| s.is_none())
            .ok_or(SockError::TooMany)?;
        let inner = match kind {
            SocketKind::Udp => Inner::Udp {
                bound: None,
                peer: None,
                queue: VecDeque::new(),
            },
            SocketKind::Tcp => Inner::Tcp {
                local_port: 0,
                conn: None,
                error: None,
                closing: false,
            },
        };
        self.sockets[slot] = Some(Socket {
            inner,
            closed_by_app: false,
        });
        Ok(Handle(slot as u32))
    }

    /// The kind of an open socket.
    pub fn kind(&self, h: Handle) -> Result<SocketKind, SockError> {
        Ok(match self.socket(h)?.inner {
            Inner::Udp { .. } => SocketKind::Udp,
            Inner::Tcp { .. } => SocketKind::Tcp,
        })
    }

    /// Number of open sockets.
    pub fn open_count(&self) -> usize {
        self.sockets.iter().filter(|s| s.is_some()).count()
    }

    fn port_in_use(&self, port: u16, kind: SocketKind) -> bool {
        self.sockets
            .iter()
            .flatten()
            .any(|s| match (&s.inner, kind) {
                (Inner::Udp { bound: Some(p), .. }, SocketKind::Udp) => *p == port,
                (
                    Inner::Tcp {
                        local_port, conn, ..
                    },
                    SocketKind::Tcp,
                ) => *local_port == port && (conn.is_some() || *local_port != 0),
                _ => false,
            })
    }

    fn alloc_ephemeral(&mut self) -> Result<u16, SockError> {
        for _ in 0..(u16::MAX - EPHEMERAL_START) {
            let port = self.next_ephemeral;
            self.next_ephemeral = if port == u16::MAX {
                EPHEMERAL_START
            } else {
                port + 1
            };
            if !self.port_in_use(port, SocketKind::Udp) && !self.port_in_use(port, SocketKind::Tcp)
            {
                return Ok(port);
            }
        }
        Err(SockError::TooMany)
    }

    /// Binds a local address. A zero port picks an ephemeral port.
    pub fn bind(&mut self, h: Handle, addr: SocketAddr) -> Result<(), SockError> {
        if !addr.ip.is_unspecified() && addr.ip != self.local_ip {
            return Err(SockError::BadArg);
        }
        let kind = self.kind(h)?;
        match &self.socket(h)?.inner {
            Inner::Udp { bound: Some(_), .. } => return Err(SockError::BadArg),
            Inner::Tcp {
                local_port, conn, ..
            } if *local_port != 0 || conn.is_some() => return Err(SockError::BadArg),
            _ => {}
        }
        let port = if addr.port == 0 {
            self.alloc_ephemeral()?
        } else {
            if self.port_in_use(addr.port, kind) {
                return Err(SockError::AddrInUse);
            }
            addr.port
        };
        let sock = self.socket_mut(h)?;
        match &mut sock.inner {
            Inner::Udp { bound, .. } => {
                if bound.is_some() {
                    return Err(SockError::BadArg);
                }
                *bound = Some(port);
            }
            Inner::Tcp {
                local_port, conn, ..
            } => {
                if conn.is_some() || *local_port != 0 {
                    return Err(SockError::BadArg);
                }
                *local_port = port;
            }
        }
        Ok(())
    }

    /// The bound local address, if any.
    pub fn local_addr(&self, h: Handle) -> Result<Option<SocketAddr>, SockError> {
        Ok(match &self.socket(h)?.inner {
            Inner::Udp { bound, .. } => bound.map(|port| SocketAddr {
                ip: self.local_ip,
                port,
            }),
            Inner::Tcp { local_port, .. } => (*local_port != 0).then_some(SocketAddr {
                ip: self.local_ip,
                port: *local_port,
            }),
        })
    }

    /// Connects a UDP socket to a default peer or starts a TCP handshake.
    /// The returned packets (a SYN for TCP) are available from
    /// [`take_packets`](Self::take_packets).
    pub fn connect(&mut self, h: Handle, remote: SocketAddr) -> Result<(), SockError> {
        if remote.port == 0 || remote.ip.version() != self.local_ip.version() {
            return Err(SockError::BadArg);
        }
        if remote.ip.is_unspecified() {
            return Err(SockError::BadArg);
        }
        let kind = self.kind(h)?;
        let now = self.now_ms;
        let bound = self.local_addr(h)?.map(|a| a.port).unwrap_or(0);
        match kind {
            SocketKind::Udp => {
                let port = if bound == 0 {
                    let p = self.alloc_ephemeral()?;
                    if let Inner::Udp { bound, .. } = &mut self.socket_mut(h)?.inner {
                        *bound = Some(p);
                    }
                    p
                } else {
                    bound
                };
                let _ = port;
                if let Inner::Udp { peer, .. } = &mut self.socket_mut(h)?.inner {
                    *peer = Some(remote);
                }
            }
            SocketKind::Tcp => {
                let port = if bound == 0 {
                    let p = self.alloc_ephemeral()?;
                    if let Inner::Tcp { local_port, .. } = &mut self.socket_mut(h)?.inner {
                        *local_port = p;
                    }
                    p
                } else {
                    bound
                };
                let local = SocketAddr {
                    ip: self.local_ip,
                    port,
                };
                let isn = self.next_isn();
                let conn = TcpConnection::connect(local, remote, isn, TCP_WINDOW);
                let out = {
                    let sock = self.socket_mut(h)?;
                    match &mut sock.inner {
                        Inner::Tcp {
                            conn: slot, error, ..
                        } => {
                            if slot.is_some() {
                                return Err(SockError::BadArg);
                            }
                            *slot = Some(conn);
                            *error = None;
                            let c = slot.as_mut().unwrap();
                            c.poll(now)
                        }
                        _ => unreachable!(),
                    }
                };
                self.queue_tcp_outputs(remote.ip, out);
            }
        }
        Ok(())
    }

    fn next_isn(&mut self) -> u32 {
        // Simple xorshift so sequence numbers vary between connections.
        let mut x = self.isn;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.isn = x;
        x
    }

    /// Sends a UDP datagram to an explicit destination (must be bound first;
    /// an unbound socket is bound to an ephemeral port automatically).
    pub fn send_to(
        &mut self,
        h: Handle,
        remote: SocketAddr,
        data: &[u8],
    ) -> Result<usize, SockError> {
        if remote.port == 0 || remote.ip.version() != self.local_ip.version() {
            return Err(SockError::BadArg);
        }
        match self.kind(h)? {
            SocketKind::Udp => {
                let port = match self.local_addr(h)? {
                    Some(a) => a.port,
                    None => {
                        let p = self.alloc_ephemeral()?;
                        if let Inner::Udp { bound, .. } = &mut self.socket_mut(h)?.inner {
                            *bound = Some(p);
                        }
                        p
                    }
                };
                let payload = if data.len() > u16::MAX as usize - 8 {
                    return Err(SockError::BadArg);
                } else {
                    data
                };
                let mut bytes = Vec::new();
                match (self.local_ip, remote.ip) {
                    (IpAddr::V4(s), IpAddr::V4(d)) => {
                        udp::build_v4(&mut bytes, s, d, port, remote.port, payload)?
                    }
                    (IpAddr::V6(s), IpAddr::V6(d)) => {
                        udp::build_v6(&mut bytes, s, d, port, remote.port, payload)?
                    }
                    _ => return Err(SockError::BadArg),
                }
                self.queue_ip(remote.ip, ipv4::PROTO_UDP, ipv6::NH_UDP, &bytes);
                Ok(payload.len())
            }
            SocketKind::Tcp => Err(SockError::BadArg),
        }
    }

    /// Sends data on a connected socket. Returns the number of accepted bytes.
    pub fn send(&mut self, h: Handle, data: &[u8]) -> Result<usize, SockError> {
        match self.kind(h)? {
            SocketKind::Udp => {
                let peer = match &self.socket(h)?.inner {
                    Inner::Udp { peer, .. } => *peer,
                    _ => None,
                };
                let peer = peer.ok_or(SockError::NotConnected)?;
                self.send_to(h, peer, data)
            }
            SocketKind::Tcp => {
                let now = self.now_ms;
                let (n, remote, out) = {
                    let sock = self.socket_mut(h)?;
                    match &mut sock.inner {
                        Inner::Tcp {
                            conn,
                            error,
                            closing,
                            ..
                        } => {
                            if let Some(e) = *error {
                                return Err(e);
                            }
                            let Some(c) = conn.as_mut() else {
                                return Err(SockError::NotConnected);
                            };
                            if *closing {
                                return Err(SockError::Closed);
                            }
                            let n = c.send(data);
                            if n == 0
                                && !matches!(c.state(), TcpState::Established | TcpState::CloseWait)
                            {
                                return Err(if c.failed() {
                                    SockError::Refused
                                } else {
                                    SockError::Closed
                                });
                            }
                            if n == 0 {
                                return Err(SockError::WouldBlock);
                            }
                            let out = c.poll(now);
                            (n, c.remote().ip, out)
                        }
                        _ => return Err(SockError::BadArg),
                    }
                };
                self.queue_tcp_outputs(remote, out);
                Ok(n)
            }
        }
    }

    /// Receives from a socket. For UDP one whole datagram is copied; if `out`
    /// is smaller it is truncated (like `recv` without `MSG_PEEK`). Returns 0
    /// for an orderly TCP EOF.
    pub fn recv(&mut self, h: Handle, out: &mut [u8]) -> Result<usize, SockError> {
        match self.recv_from(h, out) {
            Ok((n, _)) => Ok(n),
            Err(e) => Err(e),
        }
    }

    /// Like [`recv`](Self::recv), also returning the sender/datagram address
    /// (for TCP this is the peer address).
    pub fn recv_from(
        &mut self,
        h: Handle,
        out: &mut [u8],
    ) -> Result<(usize, SocketAddr), SockError> {
        let now = self.now_ms;
        let (n, remote, out_segs) = {
            let sock = self.socket_mut(h)?;
            match &mut sock.inner {
                Inner::Udp { queue, .. } => {
                    let d = queue.pop_front().ok_or(SockError::WouldBlock)?;
                    let n = d.payload.len().min(out.len());
                    out[..n].copy_from_slice(&d.payload[..n]);
                    return Ok((n, d.src));
                }
                Inner::Tcp { conn, error, .. } => {
                    let Some(c) = conn.as_mut() else {
                        return Err(SockError::NotConnected);
                    };
                    let remote = c.remote();
                    if let Some(e) = *error {
                        return Err(e);
                    }
                    let n = c.read(out);
                    if n > 0 {
                        (n, remote, c.poll(now))
                    } else {
                        match c.state() {
                            TcpState::Closed => {
                                if c.failed() {
                                    return Err(SockError::Refused);
                                } else if sock.closed_by_app {
                                    return Err(SockError::Closed);
                                }
                                return Ok((0, remote));
                            }
                            TcpState::TimeWait | TcpState::LastAck | TcpState::CloseWait => {
                                return Ok((0, remote));
                            }
                            _ => return Err(SockError::WouldBlock),
                        }
                    }
                }
            }
        };
        self.queue_tcp_outputs(remote.ip, out_segs);
        Ok((n, remote))
    }

    /// Polls readiness of one socket.
    pub fn poll(&self, h: Handle) -> Result<PollEvents, SockError> {
        let sock = self.socket(h)?;
        let mut bits = 0u8;
        match &sock.inner {
            Inner::Udp { bound, peer, queue } => {
                if !queue.is_empty() {
                    bits |= PollEvents::READABLE;
                }
                if bound.is_some() || peer.is_some() {
                    bits |= PollEvents::WRITABLE;
                }
            }
            Inner::Tcp {
                conn,
                error,
                closing,
                ..
            } => {
                let Some(c) = conn.as_ref() else {
                    bits |= PollEvents::WRITABLE;
                    return Ok(PollEvents(bits));
                };
                if c.readable() > 0 {
                    bits |= PollEvents::READABLE;
                }
                if error.is_some() || c.failed() {
                    bits |= PollEvents::ERROR;
                }
                if matches!(c.state(), TcpState::Established | TcpState::CloseWait)
                    && !*closing
                    && c.writable() > 0
                {
                    bits |= PollEvents::WRITABLE;
                }
                if c.peer_closed() && !*closing {
                    bits |= PollEvents::READABLE;
                }
                if matches!(
                    c.state(),
                    TcpState::Closed | TcpState::TimeWait | TcpState::LastAck | TcpState::Closing
                ) || *closing
                {
                    bits |= PollEvents::HANGUP;
                }
            }
        }
        Ok(PollEvents(bits))
    }

    /// Closes every open socket (used when the owning Task ends) and returns
    /// the packets queued by those closes, including FIN and RST segments.
    pub fn close_all(&mut self) -> Vec<Vec<u8>> {
        let n = self.sockets.len();
        for slot in 0..n {
            let h = Handle(slot as u32);
            if self.kind(h).is_ok() {
                let _ = self.close(h);
            }
        }
        self.take_packets()
    }

    /// Closes a socket. UDP handles are freed immediately; TCP sends a FIN and
    /// the slot is freed when the connection finishes closing.
    pub fn close(&mut self, h: Handle) -> Result<(), SockError> {
        let kind = self.kind(h)?;
        match kind {
            SocketKind::Udp => {
                let slot = h.0 as usize;
                *self.sockets.get_mut(slot).ok_or(SockError::BadHandle)? = None;
            }
            SocketKind::Tcp => {
                let now = self.now_ms;
                let local_ip = self.local_ip;
                let (out, remote, done) = {
                    let sock = self.socket_mut(h)?;
                    sock.closed_by_app = true;
                    match &mut sock.inner {
                        Inner::Tcp {
                            conn,
                            closing,
                            error,
                            ..
                        } => match conn.as_mut() {
                            Some(c) => {
                                *closing = true;
                                c.close();
                                let out = c.poll(now);
                                (
                                    out,
                                    c.remote().ip,
                                    matches!(c.state(), TcpState::Closed | TcpState::Listen),
                                )
                            }
                            None => {
                                *error = Some(SockError::Closed);
                                (Vec::new(), local_ip, true)
                            }
                        },
                        _ => unreachable!(),
                    }
                };
                self.queue_tcp_outputs(remote, out);
                if done {
                    self.sockets[h.0 as usize] = None;
                }
            }
        }
        Ok(())
    }

    /// Advances timers and collects retransmissions/window updates.
    pub fn tick(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        let mut outputs: Vec<(IpAddr, Vec<Vec<u8>>)> = Vec::new();
        let mut free: Vec<usize> = Vec::new();
        for (i, slot) in self.sockets.iter_mut().enumerate() {
            let Some(sock) = slot else { continue };
            if let Inner::Tcp {
                conn: Some(c),
                error,
                closing,
                ..
            } = &mut sock.inner
            {
                let out = c.poll(now_ms);
                if !out.is_empty() {
                    outputs.push((c.remote().ip, out));
                }
                if *closing && matches!(c.state(), TcpState::Closed) && c.failed() {
                    *error = Some(SockError::Refused);
                }
                if *closing && matches!(c.state(), TcpState::Closed) {
                    free.push(i);
                }
            }
        }
        for (ip, out) in outputs {
            self.queue_tcp_outputs(ip, out);
        }
        for i in free {
            self.sockets[i] = None;
        }
    }

    /// The number of complete IP packets waiting to be sent.
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Takes all queued outgoing IP packets in order.
    pub fn take_packets(&mut self) -> Vec<Vec<u8>> {
        self.pending.drain(..).collect()
    }

    fn queue_ip(&mut self, remote: IpAddr, proto4: u8, proto6: u8, payload: &[u8]) {
        let mut pkt = Vec::with_capacity(payload.len() + 40);
        let ok = match (self.local_ip, remote) {
            (IpAddr::V4(s), IpAddr::V4(d)) => {
                let id = self.ip_id;
                self.ip_id = self.ip_id.wrapping_add(1);
                ipv4::build(&mut pkt, s, d, proto4, 64, id, payload).is_ok()
            }
            (IpAddr::V6(s), IpAddr::V6(d)) => {
                ipv6::build(&mut pkt, s, d, proto6, 64, payload).is_ok()
            }
            _ => false,
        };
        if !ok {
            return;
        }
        if self.pending.len() >= MAX_PENDING {
            self.dropped_tx += 1;
        } else {
            self.pending.push_back(pkt);
        }
    }

    fn queue_tcp_outputs(&mut self, remote: IpAddr, segments: Vec<Vec<u8>>) {
        for seg in segments {
            self.queue_ip(remote, ipv4::PROTO_TCP, ipv6::NH_TCP, &seg);
        }
    }

    /// Feeds one received IP packet into the table.
    pub fn on_packet(&mut self, packet: &[u8], now_ms: u64) {
        self.now_ms = now_ms;
        if packet.is_empty() {
            self.dropped_rx += 1;
            return;
        }
        match packet[0] >> 4 {
            4 => match ipv4::parse(packet) {
                Ok(ip) => {
                    let src = IpAddr::V4(ip.src);
                    let dst = IpAddr::V4(ip.dst);
                    match ip.protocol {
                        ipv4::PROTO_UDP => self.on_udp_packet(src, dst, ip.payload, false),
                        ipv4::PROTO_TCP => self.on_tcp_packet(src, dst, ip.payload, now_ms),
                        _ => self.dropped_rx += 1,
                    }
                }
                Err(_) => self.dropped_rx += 1,
            },
            6 => match ipv6::parse(packet) {
                Ok(ip) => {
                    let src = IpAddr::V6(ip.src);
                    let dst = IpAddr::V6(ip.dst);
                    match ip.next_header {
                        ipv6::NH_UDP => self.on_udp_packet(src, dst, ip.payload, true),
                        ipv6::NH_TCP => self.on_tcp_packet(src, dst, ip.payload, now_ms),
                        _ => self.dropped_rx += 1,
                    }
                }
                Err(_) => self.dropped_rx += 1,
            },
            _ => self.dropped_rx += 1,
        }
    }

    fn on_udp_packet(&mut self, src: IpAddr, dst: IpAddr, payload: &[u8], v6: bool) {
        if dst != self.local_ip {
            self.dropped_rx += 1;
            return;
        }
        let parsed = if v6 {
            match (src, dst) {
                (IpAddr::V6(s), IpAddr::V6(d)) => udp::parse_v6(s, d, payload),
                _ => Err(NetError::BadAddress),
            }
        } else {
            match (src, dst) {
                (IpAddr::V4(s), IpAddr::V4(d)) => udp::parse_v4(s, d, payload),
                _ => Err(NetError::BadAddress),
            }
        };
        let datagram = match parsed {
            Ok(d) => d,
            Err(_) => {
                self.dropped_rx += 1;
                return;
            }
        };
        let sender = SocketAddr {
            ip: src,
            port: datagram.src_port,
        };
        let mut delivered = false;
        for slot in self.sockets.iter_mut().flatten() {
            if let Inner::Udp {
                bound: Some(port),
                peer,
                queue,
            } = &mut slot.inner
            {
                if *port != datagram.dst_port {
                    continue;
                }
                if peer.is_some_and(|p| p.port != datagram.src_port || p.ip != src) {
                    continue;
                }
                delivered = true;
                if queue.len() < MAX_DGRAMS && datagram.payload.len() <= MAX_DGRAM_LEN {
                    queue.push_back(Datagram {
                        src: sender,
                        payload: datagram.payload.to_vec(),
                    });
                }
                break;
            }
        }
        if !delivered {
            self.dropped_rx += 1;
        }
    }

    fn on_tcp_packet(&mut self, src: IpAddr, dst: IpAddr, payload: &[u8], now_ms: u64) {
        if dst != self.local_ip || payload.len() < start_of_tcp_data(payload) {
            self.dropped_rx += 1;
            return;
        }
        let dst_port = u16::from_be_bytes([payload[2], payload[3]]);
        let src_port = u16::from_be_bytes([payload[0], payload[1]]);
        let mut outputs: Vec<(IpAddr, Vec<Vec<u8>>)> = Vec::new();
        let mut matched = false;
        for slot in self.sockets.iter_mut().flatten() {
            let Inner::Tcp {
                local_port,
                conn,
                error,
                ..
            } = &mut slot.inner
            else {
                continue;
            };
            let Some(c) = conn.as_mut() else { continue };
            if *local_port != dst_port || c.remote().port != src_port || c.remote().ip != src {
                continue;
            }
            matched = true;
            match c.on_segment(payload, now_ms) {
                Ok(out) => {
                    if !out.is_empty() {
                        outputs.push((src, out));
                    }
                }
                Err(tcp::TcpError::Reset) => {
                    *error = Some(SockError::Refused);
                }
                Err(_) => {}
            }
            break;
        }
        if !matched {
            self.dropped_rx += 1;
        }
        for (ip, out) in outputs {
            self.queue_tcp_outputs(ip, out);
        }
    }
}

fn start_of_tcp_data(payload: &[u8]) -> usize {
    // 20 bytes is the smallest TCP segment header the table dispatches on.
    if payload.len() < tcp::TCP_HEADER_LEN {
        usize::MAX
    } else {
        tcp::TCP_HEADER_LEN
    }
}
