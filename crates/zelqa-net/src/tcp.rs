// SPDX-License-Identifier: Apache-2.0
//! TCP: segment codec and a sans-I/O connection engine (RFC 793 / 9293).
//!
//! The connection owns its send and receive buffers. It never touches a
//! clock or a socket: callers pass `now_ms`, feed received segments to
//! [`TcpConnection::on_segment`], and transmit the segments it returns.
//! `poll` retransmits on timeout and advances timers. One MSS of payload per
//! segment, a bounded out-of-order queue and a bounded send buffer keep the
//! memory use of each connection fixed.

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::{IpAddr, SocketAddr, pseudo_v4, pseudo_v6};

/// TCP flags.
pub const FIN: u8 = 0x01;
pub const SYN: u8 = 0x02;
pub const RST: u8 = 0x04;
pub const PSH: u8 = 0x08;
pub const ACK: u8 = 0x10;

/// Fixed TCP header length without options.
pub const TCP_HEADER_LEN: usize = 20;
/// Smallest MSS we accept from the peer.
pub const MIN_MSS: u16 = 536;
/// Default MSS for an Ethernet link with IPv4 (1500 - 40).
pub const DEFAULT_MSS: u16 = 1460;
/// Send buffer capacity per connection.
pub const SEND_CAP: usize = 64 * 1024;
/// Receive buffer capacity per connection.
pub const RECV_CAP: usize = 64 * 1024;
/// Maximum bytes in flight at once.
pub const MAX_INFLIGHT: u32 = 32 * 1024;
/// Maximum out-of-order segments remembered.
pub const MAX_OOO: usize = 16;
/// Initial retransmission timeout in milliseconds.
pub const INITIAL_RTO_MS: u64 = 300;
/// Largest retransmission timeout after backoff.
pub const MAX_RTO_MS: u64 = 30_000;
/// Retransmissions before the connection gives up.
pub const MAX_RETRIES: u32 = 8;
/// TIME_WAIT duration (2 * MSL) in milliseconds.
pub const TIME_WAIT_MS: u64 = 60_000;

/// A parsed TCP segment. `payload` is trimmed to the declared segment
/// length, so Ethernet padding is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpSegment<'a> {
    pub src_port: u16,
    pub dst_port: u16,
    pub seq: u32,
    pub ack: u32,
    pub data_offset: usize,
    pub flags: u8,
    pub window: u16,
    pub urgent: u16,
    pub options: &'a [u8],
    pub payload: &'a [u8],
}

/// Wrong port, which is not an error for the segment parser but means the
/// segment belongs to another connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TcpError {
    /// The segment is malformed (maps to a [`NetError`]).
    Malformed(NetError),
    /// Connection refused with RST.
    Reset,
    /// The connection is closed or has failed.
    Closed,
    /// A segment arrived for the wrong address family or ports.
    WrongConnection,
}

impl From<NetError> for TcpError {
    fn from(e: NetError) -> Self {
        TcpError::Malformed(e)
    }
}

fn tcp_checksum(src: IpAddr, dst: IpAddr, segment: &[u8]) -> u16 {
    match (src, dst) {
        (IpAddr::V4(s), IpAddr::V4(d)) => pseudo_v4(s, d, crate::ipv4::PROTO_TCP, segment),
        (IpAddr::V6(s), IpAddr::V6(d)) => pseudo_v6(s, d, crate::ipv6::NH_TCP, segment),
        // Mixed families cannot be built; the caller rejects them before this.
        _ => 0xffff,
    }
}

/// Parses and validates a TCP segment for the given addresses. The header
/// length is 5..=15 words, the segment must fit in `segment`, and the
/// checksum over the pseudo-header must verify.
pub fn parse(segment: &[u8], src: IpAddr, dst: IpAddr) -> Result<TcpSegment<'_>, NetError> {
    if segment.len() < TCP_HEADER_LEN {
        return Err(NetError::Short);
    }
    let data_offset = usize::from(segment[12] >> 4) * 4;
    if data_offset < TCP_HEADER_LEN || data_offset > segment.len() {
        return Err(NetError::BadHeader);
    }
    if tcp_checksum(src, dst, segment) != 0 {
        return Err(NetError::BadChecksum);
    }
    Ok(TcpSegment {
        src_port: u16::from_be_bytes([segment[0], segment[1]]),
        dst_port: u16::from_be_bytes([segment[2], segment[3]]),
        seq: u32::from_be_bytes([segment[4], segment[5], segment[6], segment[7]]),
        ack: u32::from_be_bytes([segment[8], segment[9], segment[10], segment[11]]),
        data_offset,
        flags: segment[13],
        window: u16::from_be_bytes([segment[14], segment[15]]),
        urgent: u16::from_be_bytes([segment[18], segment[19]]),
        options: &segment[TCP_HEADER_LEN..data_offset],
        payload: &segment[data_offset..],
    })
}

/// Builds a TCP segment (header, options, payload) with its checksum.
/// Both addresses must be the same family.
#[allow(clippy::too_many_arguments)]
pub fn build(
    out: &mut Vec<u8>,
    src: IpAddr,
    dst: IpAddr,
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    options: &[u8],
    payload: &[u8],
) -> Result<(), NetError> {
    if src.version() != dst.version() {
        return Err(NetError::BadField);
    }
    if !options.len().is_multiple_of(4) {
        return Err(NetError::BadHeader);
    }
    let header_len = TCP_HEADER_LEN + options.len();
    if header_len > 60 {
        return Err(NetError::BadHeader);
    }
    if options.len() > 40 {
        return Err(NetError::BadHeader);
    }
    let total = header_len + payload.len();
    if total > usize::from(u16::MAX) {
        return Err(NetError::TooLong);
    }
    let start = out.len();
    out.extend_from_slice(&src_port.to_be_bytes());
    out.extend_from_slice(&dst_port.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&ack.to_be_bytes());
    out.push(((header_len / 4) << 4) as u8);
    out.push(flags);
    out.extend_from_slice(&window.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]); // checksum and urgent pointer
    out.extend_from_slice(options);
    out.extend_from_slice(payload);
    let sum = tcp_checksum(src, dst, &out[start..]);
    out[start + 16..start + 18].copy_from_slice(&sum.to_be_bytes());
    Ok(())
}

/// Builds a segment into a fresh buffer.
#[allow(clippy::too_many_arguments)]
pub fn build_raw(
    src: IpAddr,
    dst: IpAddr,
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    options: &[u8],
    payload: &[u8],
) -> Result<Vec<u8>, NetError> {
    let mut out = Vec::with_capacity(TCP_HEADER_LEN + options.len() + payload.len());
    build(
        &mut out, src, dst, src_port, dst_port, seq, ack, flags, window, options, payload,
    )?;
    Ok(out)
}

/// Reads the MSS option from a SYN segment's options. Returns `None` for
/// absent, malformed or out-of-range options; the caller falls back to
/// [`DEFAULT_MSS`].
pub fn parse_mss(options: &[u8]) -> Option<u16> {
    let mut i = 0usize;
    while i < options.len() {
        match options[i] {
            0 => break,
            1 => i += 1,
            kind => {
                if i + 1 >= options.len() {
                    return None;
                }
                let len = usize::from(options[i + 1]);
                if len < 2 || i + len > options.len() {
                    return None;
                }
                if kind == 2 {
                    if len != 4 {
                        return None;
                    }
                    let mss = u16::from_be_bytes([options[i + 2], options[i + 3]]);
                    return (mss >= MIN_MSS).then_some(mss);
                }
                i += len;
            }
        }
    }
    None
}

/// The MSS option bytes for a SYN segment.
pub fn mss_option(mss: u16) -> [u8; 4] {
    [2, 4, (mss >> 8) as u8, mss as u8]
}

/// The TCP state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Closed,
    Listen,
    SynSent,
    SynRcvd,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
}

fn seq_lt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

fn seq_le(a: u32, b: u32) -> bool {
    a == b || seq_lt(a, b)
}

fn seq_gt(a: u32, b: u32) -> bool {
    seq_lt(b, a)
}

#[derive(Debug, Clone)]
struct OooSegment {
    seq: u32,
    payload: Vec<u8>,
    fin: bool,
}

/// One TCP connection endpoint.
#[derive(Debug, Clone)]
pub struct TcpConnection {
    local: SocketAddr,
    remote: SocketAddr,
    state: State,
    iss: u32,
    snd_una: u32,
    snd_nxt: u32,
    snd_wnd: u16,
    irs: u32,
    rcv_nxt: u32,
    rcv_wnd: u16,
    peer_mss: u16,
    our_mss: u16,
    /// Data that has not been acknowledged yet; byte 0 is at `snd_una`.
    send_buf: Vec<u8>,
    /// How many bytes of `send_buf` have been transmitted at least once.
    unsent: usize,
    /// Received in-order bytes not yet read by the application.
    recv_buf: Vec<u8>,
    /// Out-of-order segments, at most [`MAX_OOO`].
    ooo: Vec<OooSegment>,
    /// A FIN was received (in order, or recorded for later).
    peer_fin_seq: Option<u32>,
    peer_fin: bool,
    /// FIN was requested by the application.
    close_requested: bool,
    fin_sent: bool,
    fin_seq: u32,
    rto_ms: u64,
    rto_deadline: u64,
    retries: u32,
    time_wait_deadline: u64,
    syn_pending: bool,
    window_update: bool,
    /// The window the peer was last told of.
    told: core::cell::Cell<u16>,
    last_activity_ms: u64,
    /// Set when the connection is closed or reset.
    failed: bool,
}

impl TcpConnection {
    fn new(local: SocketAddr, remote: SocketAddr, iss: u32, rcv_wnd: u16) -> Self {
        let rcv_wnd = rcv_wnd.max(1);
        TcpConnection {
            local,
            remote,
            state: State::Closed,
            iss,
            snd_una: iss,
            snd_nxt: iss,
            snd_wnd: 0,
            irs: 0,
            rcv_nxt: 0,
            rcv_wnd,
            peer_mss: DEFAULT_MSS,
            our_mss: DEFAULT_MSS,
            send_buf: Vec::new(),
            unsent: 0,
            recv_buf: Vec::new(),
            ooo: Vec::new(),
            peer_fin_seq: None,
            peer_fin: false,
            close_requested: false,
            fin_sent: false,
            fin_seq: 0,
            rto_ms: INITIAL_RTO_MS,
            rto_deadline: 0,
            retries: 0,
            time_wait_deadline: 0,
            syn_pending: false,
            window_update: false,
            told: core::cell::Cell::new(rcv_wnd),
            last_activity_ms: 0,
            failed: false,
        }
    }

    /// An active endpoint; call [`poll`](Self::poll) to get the SYN.
    pub fn connect(local: SocketAddr, remote: SocketAddr, iss: u32, rcv_wnd: u16) -> Self {
        let mut c = Self::new(local, remote, iss, rcv_wnd);
        c.state = State::SynSent;
        c.snd_nxt = iss.wrapping_add(1);
        c.syn_pending = true;
        c.rto_deadline = INITIAL_RTO_MS;
        c
    }

    /// A passive endpoint waiting for a SYN from a peer with the same IP as
    /// the local address (tests and loopback).
    pub fn listen(local: SocketAddr, iss: u32, rcv_wnd: u16) -> Self {
        Self::listen_for(local, local.ip, iss, rcv_wnd)
    }

    /// A passive endpoint waiting for a SYN from `remote_ip`.
    pub fn listen_for(local: SocketAddr, remote_ip: IpAddr, iss: u32, rcv_wnd: u16) -> Self {
        let mut c = Self::new(
            local,
            SocketAddr {
                ip: remote_ip,
                port: 0,
            },
            iss,
            rcv_wnd,
        );
        c.state = State::Listen;
        c
    }

    /// The address family/config of the local side.
    pub fn local(&self) -> SocketAddr {
        self.local
    }

    /// The peer address.
    pub fn remote(&self) -> SocketAddr {
        self.remote
    }

    /// The current state.
    pub fn state(&self) -> State {
        self.state
    }

    /// True when the connection has failed (reset or too many retries).
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// The negotiated peer MSS.
    pub fn peer_mss(&self) -> u16 {
        self.peer_mss
    }

    /// Bytes received and not yet read.
    pub fn readable(&self) -> usize {
        self.recv_buf.len()
    }

    /// Next sequence number to send.
    pub fn snd_nxt(&self) -> u32 {
        self.snd_nxt
    }

    /// Next sequence number expected from the peer.
    pub fn rcv_nxt(&self) -> u32 {
        self.rcv_nxt
    }

    /// Free space in the send buffer.
    pub fn writable(&self) -> usize {
        SEND_CAP.saturating_sub(self.send_buf.len())
    }

    /// True when the peer has closed its direction.
    pub fn peer_closed(&self) -> bool {
        self.peer_fin
    }

    /// Queues application bytes. Returns how many were accepted (0 if the
    /// connection is not established or the buffer is full).
    pub fn send(&mut self, data: &[u8]) -> usize {
        if !matches!(self.state, State::Established | State::CloseWait) {
            return 0;
        }
        let n = data.len().min(self.writable());
        self.send_buf.extend_from_slice(&data[..n]);
        n
    }

    /// Starts an orderly close. A FIN is sent when all queued data has been
    /// sent; the state moves to FIN_WAIT_1 or LAST_ACK once it is on the wire.
    pub fn close(&mut self) {
        match self.state {
            State::Established | State::CloseWait => self.close_requested = true,
            State::Listen | State::SynSent | State::SynRcvd => {
                self.state = State::Closed;
                self.failed = true;
            }
            _ => {}
        }
    }

    /// Reads received bytes into `out`.
    pub fn read(&mut self, out: &mut [u8]) -> usize {
        let n = out.len().min(self.recv_buf.len());
        out[..n].copy_from_slice(&self.recv_buf[..n]);
        self.recv_buf.drain(..n);
        // The peer is told when there is room again that is worth filling. It waits
        // rather than send a sliver into what is left of the window it last heard of,
        // so being told only that a full buffer has opened is not enough: the
        // connection stands still until a timer of the peer's runs out.
        let gained = self.advertised_window().saturating_sub(self.told.get());
        let worth = (self.rcv_wnd / 2).min(self.our_mss);
        if n > 0
            && gained >= worth.max(1)
            && matches!(
                self.state,
                State::Established | State::FinWait1 | State::FinWait2
            )
        {
            self.window_update = true;
        }
        n
    }

    fn advertised_window(&self) -> u16 {
        self.rcv_wnd.saturating_sub(self.recv_buf.len() as u16)
    }

    fn emit(
        &self,
        out: &mut Vec<Vec<u8>>,
        seq: u32,
        ack: u32,
        flags: u8,
        options: &[u8],
        payload: &[u8],
    ) {
        self.told.set(self.advertised_window());
        let mut seg = Vec::with_capacity(TCP_HEADER_LEN + options.len() + payload.len());
        if build(
            &mut seg,
            self.local.ip,
            self.remote.ip,
            self.local.port,
            self.remote.port,
            seq,
            ack,
            flags,
            self.advertised_window(),
            options,
            payload,
        )
        .is_ok()
        {
            out.push(seg);
        }
    }

    fn arm_rto(&mut self, now_ms: u64) {
        self.rto_deadline = now_ms.saturating_add(self.rto_ms);
    }

    fn has_unacked(&self) -> bool {
        if matches!(self.state, State::SynSent | State::SynRcvd) {
            return true;
        }
        if !self.send_buf.is_empty() {
            return true;
        }
        if self.fin_sent && seq_lt(self.snd_una, self.fin_seq.wrapping_add(1)) {
            return true;
        }
        false
    }

    /// Sends as many pending data bytes (and a FIN when due) as the window
    /// and the in-flight cap allow.
    fn flush(&mut self, out: &mut Vec<Vec<u8>>) {
        if !matches!(
            self.state,
            State::Established | State::CloseWait | State::FinWait1 | State::LastAck
        ) {
            return;
        }
        let mss = usize::from(self.peer_mss.min(self.our_mss));
        loop {
            let inflight = self.snd_nxt.wrapping_sub(self.snd_una);
            let window = u32::from(self.snd_wnd);
            let cap = inflight.min(MAX_INFLIGHT);
            let room = window.min(MAX_INFLIGHT).saturating_sub(cap);
            if room == 0 {
                break;
            }
            if self.unsent < self.send_buf.len() {
                let avail = self.send_buf.len() - self.unsent;
                let n = avail.min(mss).min(room as usize);
                let seq = self.snd_una.wrapping_add(self.unsent as u32);
                let payload = self.send_buf[self.unsent..self.unsent + n].to_vec();
                self.unsent += n;
                self.snd_nxt = self.snd_nxt.wrapping_add(n as u32);
                self.emit(out, seq, self.rcv_nxt, ACK | PSH, &[], &payload);
                if self.rto_deadline == 0 {
                    self.arm_rto(self.last_activity_ms);
                }
                continue;
            }
            // All queued data is sent; send the FIN if closing and room.
            if self.close_requested
                && !self.fin_sent
                && matches!(self.state, State::Established | State::CloseWait)
            {
                self.fin_seq = self.snd_nxt;
                self.fin_sent = true;
                self.snd_nxt = self.snd_nxt.wrapping_add(1);
                self.state = if self.state == State::Established {
                    State::FinWait1
                } else {
                    State::LastAck
                };
                let seq = self.fin_seq;
                self.emit(out, seq, self.rcv_nxt, FIN | ACK, &[], &[]);
                if self.rto_deadline == 0 {
                    self.arm_rto(self.last_activity_ms);
                }
            }
            break;
        }
    }

    /// Advances timers: SYN retransmission, data retransmission with
    /// exponential backoff, and TIME_WAIT expiry.
    pub fn poll(&mut self, now_ms: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        self.last_activity_ms = now_ms;
        match self.state {
            State::Closed | State::Listen => return out,
            State::TimeWait => {
                if now_ms >= self.time_wait_deadline {
                    self.state = State::Closed;
                }
                return out;
            }
            _ => {}
        }
        if self.syn_pending {
            let options = mss_option(self.our_mss);
            let seq = self.iss;
            if self.state == State::SynSent {
                self.emit(&mut out, seq, 0, SYN, &options, &[]);
            } else {
                self.emit(&mut out, seq, self.rcv_nxt, SYN | ACK, &options, &[]);
            }
            self.syn_pending = false;
            self.rto_deadline = now_ms.saturating_add(self.rto_ms);
            return out;
        }
        if self.rto_deadline != 0 && now_ms >= self.rto_deadline && self.has_unacked() {
            if self.retries >= MAX_RETRIES {
                self.failed = true;
                self.state = State::Closed;
                return out;
            }
            self.retries += 1;
            self.rto_ms = (self.rto_ms * 2).min(MAX_RTO_MS);
            self.rto_deadline = now_ms.saturating_add(self.rto_ms);
            // Go back to the oldest unacknowledged byte and resend.
            self.unsent = 0;
            if self.state == State::SynSent {
                let options = mss_option(self.our_mss);
                self.emit(&mut out, self.iss, 0, SYN, &options, &[]);
            } else if self.state == State::SynRcvd {
                let options = mss_option(self.our_mss);
                self.emit(&mut out, self.iss, self.rcv_nxt, SYN | ACK, &options, &[]);
            } else {
                // Rewind to the oldest unacknowledged byte and resend.
                self.unsent = 0;
                self.snd_nxt = self.snd_una;
                self.flush(&mut out);
                if self.close_requested
                    && self.fin_sent
                    && self.snd_una == self.fin_seq
                    && self.snd_nxt == self.fin_seq
                {
                    self.snd_nxt = self.snd_nxt.wrapping_add(1);
                    self.emit(&mut out, self.fin_seq, self.rcv_nxt, FIN | ACK, &[], &[]);
                }
            }
            return out;
        }
        if self.window_update {
            self.window_update = false;
            self.ack(&mut out, self.snd_nxt, self.rcv_nxt, ACK);
        }
        // Send queued data that was waiting for window space.
        self.flush(&mut out);
        out
    }

    fn ack(&mut self, out: &mut Vec<Vec<u8>>, seq: u32, ack: u32, flags: u8) {
        self.emit(out, seq, ack, flags, &[], &[]);
    }

    /// Processes one received segment and returns the segments to send.
    pub fn on_segment(&mut self, segment: &[u8], now_ms: u64) -> Result<Vec<Vec<u8>>, TcpError> {
        let seg = parse(segment, self.remote.ip, self.local.ip)?;
        if seg.dst_port != self.local.port
            || (self.state != State::Listen && seg.src_port != self.remote.port)
        {
            return Err(TcpError::WrongConnection);
        }
        let mut out = Vec::new();
        self.last_activity_ms = now_ms;
        if self.state == State::Closed {
            if seg.flags & RST == 0 {
                self.emit(&mut out, seg.ack, seg.seq.wrapping_add(1), RST, &[], &[]);
            }
            return Ok(out);
        }
        if seg.flags & RST != 0 {
            // Accept a reset only when the sequence number is in window.
            if seq_le(self.rcv_nxt, seg.seq.wrapping_add(1))
                && seq_le(seg.seq, self.rcv_nxt.wrapping_add(u32::from(self.rcv_wnd)))
            {
                self.state = State::Closed;
                self.failed = true;
                self.syn_pending = false;
                return Err(TcpError::Reset);
            }
            return Ok(out);
        }
        match self.state {
            State::Listen => {
                if seg.flags & SYN != 0 && seg.flags & ACK == 0 {
                    self.remote = SocketAddr {
                        ip: self.remote.ip,
                        port: seg.src_port,
                    };
                    self.irs = seg.seq;
                    self.rcv_nxt = seg.seq.wrapping_add(1);
                    self.peer_mss = parse_mss(seg.options).unwrap_or(DEFAULT_MSS);
                    self.snd_wnd = seg.window;
                    self.state = State::SynRcvd;
                    self.syn_pending = true;
                    self.rto_ms = INITIAL_RTO_MS;
                    self.retries = 0;
                    self.snd_una = self.iss;
                    self.snd_nxt = self.iss.wrapping_add(1);
                    self.flush(&mut out);
                    if out.is_empty() {
                        let options = mss_option(self.our_mss);
                        self.emit(&mut out, self.iss, self.rcv_nxt, SYN | ACK, &options, &[]);
                    }
                    self.syn_pending = false;
                    self.arm_rto(now_ms);
                }
                return Ok(out);
            }
            State::SynSent => {
                if seg.flags & SYN != 0
                    && seg.flags & ACK != 0
                    && seg.ack == self.iss.wrapping_add(1)
                {
                    self.irs = seg.seq;
                    self.rcv_nxt = seg.seq.wrapping_add(1);
                    self.snd_una = seg.ack;
                    self.snd_wnd = seg.window;
                    self.peer_mss = parse_mss(seg.options).unwrap_or(DEFAULT_MSS);
                    self.state = State::Established;
                    self.syn_pending = false;
                    self.retries = 0;
                    self.rto_ms = INITIAL_RTO_MS;
                    self.rto_deadline = 0;
                    self.ack(&mut out, self.snd_nxt, self.rcv_nxt, ACK);
                    self.flush(&mut out);
                } else if seg.flags & SYN != 0 && seg.flags & ACK == 0 {
                    // Simultaneous open: answer with SYN-ACK.
                    self.irs = seg.seq;
                    self.rcv_nxt = seg.seq.wrapping_add(1);
                    self.snd_wnd = seg.window;
                    self.peer_mss = parse_mss(seg.options).unwrap_or(DEFAULT_MSS);
                    self.state = State::SynRcvd;
                    let options = mss_option(self.our_mss);
                    self.emit(&mut out, self.iss, self.rcv_nxt, SYN | ACK, &options, &[]);
                }
                return Ok(out);
            }
            State::SynRcvd => {
                if seg.flags & SYN != 0 && seg.flags & ACK == 0 {
                    // Duplicate SYN: resend SYN-ACK.
                    let options = mss_option(self.our_mss);
                    self.emit(&mut out, self.iss, self.rcv_nxt, SYN | ACK, &options, &[]);
                    return Ok(out);
                }
                if seg.flags & ACK == 0 || seg.ack != self.iss.wrapping_add(1) {
                    return Ok(out);
                }
                self.snd_una = seg.ack;
                self.snd_wnd = seg.window;
                self.state = State::Established;
                self.syn_pending = false;
                self.retries = 0;
                self.rto_deadline = 0;
                // Fall through to process any data in this segment.
            }
            _ => {
                // Validate the ACK: it must not acknowledge data we never sent.
                if seg.flags & ACK != 0 {
                    if seq_gt(seg.ack, self.snd_nxt) {
                        self.ack(&mut out, self.snd_nxt, self.rcv_nxt, ACK);
                        return Ok(out);
                    }
                    self.process_ack(&mut out, &seg, now_ms);
                }
            }
        }

        // Process payload and FIN for established and closing states.
        if matches!(
            self.state,
            State::Established
                | State::FinWait1
                | State::FinWait2
                | State::CloseWait
                | State::Closing
                | State::LastAck
                | State::TimeWait
        ) {
            let need_ack = self.process_data(&seg, now_ms);
            let mut acked = false;
            if need_ack {
                self.ack(&mut out, self.snd_nxt, self.rcv_nxt, ACK);
                acked = true;
            }
            let _ = acked;
            // State reactions to a received FIN.
            if self.peer_fin {
                match self.state {
                    State::Established => self.state = State::CloseWait,
                    State::FinWait1 => self.state = State::Closing,
                    State::FinWait2 => {
                        self.state = State::TimeWait;
                        self.time_wait_deadline = now_ms.saturating_add(TIME_WAIT_MS);
                    }
                    State::Closing if self.fin_sent => {
                        self.state = State::TimeWait;
                        self.time_wait_deadline = now_ms.saturating_add(TIME_WAIT_MS);
                    }
                    _ => {}
                }
            }
            if self.close_requested {
                self.flush(&mut out);
            }
            // Data that arrived while we were sending an ACK.
            if self.state == State::Established {
                self.flush(&mut out);
            }
        }
        Ok(out)
    }

    fn process_ack(&mut self, out: &mut Vec<Vec<u8>>, seg: &TcpSegment<'_>, now_ms: u64) {
        self.snd_wnd = seg.window;
        if seq_le(seg.ack, self.snd_una) {
            if self.snd_una != seg.ack {
                // Old acknowledgement; just refresh the window.
                let _ = out;
            }
            return;
        }
        let acked = seg.ack.wrapping_sub(self.snd_una);
        let data_start = self.snd_una;
        // Bytes of data covered by this ACK (FIN takes one sequence number
        // after the data).
        let data_acked = usize::try_from(acked)
            .unwrap_or(usize::MAX)
            .min(self.send_buf.len());
        let remaining_ack = acked - data_acked as u32;
        if data_acked > 0 {
            self.send_buf.drain(..data_acked);
            self.unsent = self.unsent.saturating_sub(data_acked);
        }
        if remaining_ack > 0
            && self.fin_sent
            && data_start.wrapping_add(data_acked as u32) == self.fin_seq
        {
            self.fin_acked();
        }
        self.snd_una = self.snd_una.wrapping_add(acked);
        if self.send_buf.is_empty() && !(self.fin_sent && self.snd_una == self.fin_seq) {
            self.rto_deadline = 0;
            self.retries = 0;
            self.rto_ms = INITIAL_RTO_MS;
        } else {
            self.arm_rto(now_ms);
        }
        // If everything queued (including a pending close) is now acked, move on.
        if self.close_requested && self.send_buf.is_empty() && !self.fin_sent {
            self.flush(out);
        }
    }

    fn fin_acked(&mut self) {
        match self.state {
            State::FinWait1 => self.state = State::FinWait2,
            State::Closing => {
                self.state = State::TimeWait;
                self.time_wait_deadline = self.last_activity_ms.saturating_add(TIME_WAIT_MS);
            }
            State::LastAck => self.state = State::Closed,
            _ => {}
        }
    }

    /// Processes payload and FIN. Returns true when an ACK should be sent.
    fn process_data(&mut self, seg: &TcpSegment<'_>, _now_ms: u64) -> bool {
        let mut ack = false;
        let len = seg.payload.len() as u32;
        let seg_end = seg.seq.wrapping_add(len);
        if len > 0 {
            if seg.seq == self.rcv_nxt {
                let room = self.rcv_wnd.saturating_sub(self.recv_buf.len() as u16) as usize;
                let take = seg.payload.len().min(room);
                if take > 0 {
                    self.recv_buf.extend_from_slice(&seg.payload[..take]);
                    self.rcv_nxt = self.rcv_nxt.wrapping_add(take as u32);
                    ack = true;
                    if take < seg.payload.len() {
                        // Window full; the peer will retransmit the rest.
                        return true;
                    }
                }
            } else if seq_lt(seg.seq, self.rcv_nxt) {
                // Overlap with already received bytes.
                let overlap = self.rcv_nxt.wrapping_sub(seg.seq);
                if overlap < len {
                    let off = overlap as usize;
                    let room = self.rcv_wnd.saturating_sub(self.recv_buf.len() as u16) as usize;
                    let take = (seg.payload.len() - off).min(room);
                    if take > 0 {
                        self.recv_buf
                            .extend_from_slice(&seg.payload[off..off + take]);
                        self.rcv_nxt = self.rcv_nxt.wrapping_add(take as u32);
                    }
                    ack = true;
                }
            } else {
                // Out of order: remember it if it is inside the receive window.
                let offset = seg.seq.wrapping_sub(self.rcv_nxt);
                let window = u32::from(self.rcv_wnd);
                if offset < window && self.ooo.len() < MAX_OOO {
                    let dup = self.ooo.iter().any(|o| {
                        o.seq == seg.seq && o.payload.len() == seg.payload.len() && !o.fin
                    });
                    if !dup {
                        self.ooo.push(OooSegment {
                            seq: seg.seq,
                            payload: seg.payload.to_vec(),
                            fin: false,
                        });
                    }
                    ack = true;
                }
            }
        }
        if seg.flags & FIN != 0 {
            let fin_at = seg_end;
            if fin_at == self.rcv_nxt {
                self.rcv_nxt = self.rcv_nxt.wrapping_add(1);
                self.peer_fin = true;
                self.peer_fin_seq = Some(fin_at);
                ack = true;
            } else if seq_gt(fin_at, self.rcv_nxt) {
                self.ooo.push(OooSegment {
                    seq: fin_at,
                    payload: Vec::new(),
                    fin: true,
                });
                ack = true;
            }
        }
        // Drain any out-of-order segments that now line up.
        loop {
            let mut progress = false;
            if let Some(pos) = self
                .ooo
                .iter()
                .position(|o| !o.payload.is_empty() && o.seq == self.rcv_nxt)
            {
                let o = self.ooo.remove(pos);
                let room = self.rcv_wnd.saturating_sub(self.recv_buf.len() as u16) as usize;
                let take = o.payload.len().min(room);
                if take == 0 {
                    self.ooo.push(o);
                    break;
                }
                self.recv_buf.extend_from_slice(&o.payload[..take]);
                self.rcv_nxt = self.rcv_nxt.wrapping_add(take as u32);
                ack = true;
                progress = true;
                if take < o.payload.len() {
                    let rest = OooSegment {
                        seq: self.rcv_nxt,
                        payload: o.payload[take..].to_vec(),
                        fin: false,
                    };
                    self.ooo.push(rest);
                    break;
                }
            }
            if let Some(p) = self
                .ooo
                .iter()
                .position(|o| o.payload.is_empty() && o.fin && o.seq == self.rcv_nxt)
            {
                self.ooo.remove(p);
                self.rcv_nxt = self.rcv_nxt.wrapping_add(1);
                self.peer_fin = true;
                self.peer_fin_seq = Some(self.rcv_nxt.wrapping_sub(1));
                ack = true;
                progress = true;
            }
            if !progress {
                break;
            }
        }
        ack
    }
}

/// True when `a` comes before `b` in TCP sequence space (exposed for tests).
pub fn before(a: u32, b: u32) -> bool {
    seq_lt(a, b)
}

/// True when `a` is at or before `b` in TCP sequence space.
pub fn at_or_before(a: u32, b: u32) -> bool {
    seq_le(a, b)
}
