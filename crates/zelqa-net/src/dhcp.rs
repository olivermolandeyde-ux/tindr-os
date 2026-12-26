// SPDX-License-Identifier: Apache-2.0
//! DHCPv4 client state machine (RFC 2131).
//!
//! The client is pure logic: it takes the current time in milliseconds and
//! received messages, and returns the next message to send. The caller does
//! the UDP I/O (client port 68, server port 67).

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::{Ipv4Addr, MacAddr};

/// Size of a DHCP message up to and including the magic cookie.
pub const DHCP_HEADER_LEN: usize = 236;
/// Offset of the four-byte magic cookie.
pub const COOKIE_OFFSET: usize = 236;
/// The DHCP magic cookie.
pub const MAGIC_COOKIE: [u8; 4] = [99, 130, 83, 99];
/// Largest message the parser accepts.
pub const MAX_MESSAGE: usize = 1500;

/// DHCP message types (option 53).
pub const DISCOVER: u8 = 1;
pub const OFFER: u8 = 2;
pub const REQUEST: u8 = 3;
pub const DECLINE: u8 = 4;
pub const ACK: u8 = 5;
pub const NAK: u8 = 6;
pub const RELEASE: u8 = 7;
pub const INFORM: u8 = 8;

/// Option codes the client uses.
pub const OPT_SUBNET_MASK: u8 = 1;
pub const OPT_ROUTER: u8 = 3;
pub const OPT_DNS: u8 = 6;
pub const OPT_REQUESTED_IP: u8 = 50;
pub const OPT_LEASE_TIME: u8 = 51;
pub const OPT_MESSAGE_TYPE: u8 = 53;
pub const OPT_SERVER_ID: u8 = 54;
pub const OPT_WANTED: u8 = 55;
pub const OPT_RENEWAL_TIME: u8 = 58;
pub const OPT_REBINDING_TIME: u8 = 59;
pub const OPT_END: u8 = 255;

/// Default retransmission interval in milliseconds.
pub const RETRY_MS: u64 = 1000;
/// Maximum retransmission interval after exponential backoff.
pub const MAX_RETRY_MS: u64 = 8000;

/// A parsed DHCP message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DhcpMessage {
    pub op: u8,
    pub xid: u32,
    pub secs: u16,
    pub broadcast: bool,
    pub ciaddr: Ipv4Addr,
    pub yiaddr: Ipv4Addr,
    pub siaddr: Ipv4Addr,
    pub giaddr: Ipv4Addr,
    pub chaddr: MacAddr,
    pub message_type: Option<u8>,
    pub subnet_mask: Option<Ipv4Addr>,
    pub router: Option<Ipv4Addr>,
    pub dns: Option<Ipv4Addr>,
    pub lease_time: Option<u32>,
    pub server_id: Option<Ipv4Addr>,
    pub renewal_time: Option<u32>,
    pub rebinding_time: Option<u32>,
}

fn opt_ipv4(value: &[u8]) -> Option<Ipv4Addr> {
    (value.len() == 4).then(|| Ipv4Addr([value[0], value[1], value[2], value[3]]))
}

fn opt_u32(value: &[u8]) -> Option<u32> {
    (value.len() == 4).then(|| u32::from_be_bytes([value[0], value[1], value[2], value[3]]))
}

/// Parses a DHCPv4 message. Options after the magic cookie are walked with a
/// bound on option count; malformed option lengths, a missing cookie or a
/// short buffer return [`NetError`].
pub fn parse(packet: &[u8]) -> Result<DhcpMessage, NetError> {
    if packet.len() < COOKIE_OFFSET + 4 {
        return Err(NetError::Short);
    }
    if packet.len() > MAX_MESSAGE {
        return Err(NetError::TooLong);
    }
    if packet[COOKIE_OFFSET..COOKIE_OFFSET + 4] != MAGIC_COOKIE {
        return Err(NetError::BadField);
    }
    if packet[0] != 1 && packet[0] != 2 {
        return Err(NetError::BadField);
    }
    if packet[1] != 1 || packet[2] != 6 {
        return Err(NetError::BadField);
    }
    let mut chaddr = [0u8; 6];
    chaddr.copy_from_slice(&packet[28..34]);
    let mut msg = DhcpMessage {
        op: packet[0],
        xid: u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]),
        secs: u16::from_be_bytes([packet[8], packet[9]]),
        broadcast: u16::from_be_bytes([packet[10], packet[11]]) & 0x8000 != 0,
        ciaddr: Ipv4Addr([packet[12], packet[13], packet[14], packet[15]]),
        yiaddr: Ipv4Addr([packet[16], packet[17], packet[18], packet[19]]),
        siaddr: Ipv4Addr([packet[20], packet[21], packet[22], packet[23]]),
        giaddr: Ipv4Addr([packet[24], packet[25], packet[26], packet[27]]),
        chaddr: MacAddr(chaddr),
        message_type: None,
        subnet_mask: None,
        router: None,
        dns: None,
        lease_time: None,
        server_id: None,
        renewal_time: None,
        rebinding_time: None,
    };
    let mut i = COOKIE_OFFSET + 4;
    let mut options = 0usize;
    while i < packet.len() {
        let code = packet[i];
        i += 1;
        if code == OPT_END {
            break;
        }
        if code == 0 {
            continue; // pad
        }
        if i >= packet.len() {
            return Err(NetError::Short);
        }
        let len = usize::from(packet[i]);
        i += 1;
        if len > packet.len() - i {
            return Err(NetError::Short);
        }
        let value = &packet[i..i + len];
        i += len;
        options += 1;
        if options > 64 {
            return Err(NetError::BadField);
        }
        match code {
            OPT_MESSAGE_TYPE => {
                if len != 1 {
                    return Err(NetError::BadLength);
                }
                msg.message_type = Some(value[0]);
            }
            OPT_SUBNET_MASK => msg.subnet_mask = opt_ipv4(value),
            OPT_ROUTER => {
                if msg.router.is_none() {
                    msg.router = opt_ipv4(value);
                }
            }
            OPT_DNS => {
                if msg.dns.is_none() {
                    msg.dns = opt_ipv4(value);
                }
            }
            OPT_LEASE_TIME => msg.lease_time = opt_u32(value),
            OPT_SERVER_ID => msg.server_id = opt_ipv4(value),
            OPT_RENEWAL_TIME => msg.renewal_time = opt_u32(value),
            OPT_REBINDING_TIME => msg.rebinding_time = opt_u32(value),
            _ => {}
        }
    }
    Ok(msg)
}

/// Builds a DHCP message with the given type and extra options.
fn build(
    mac: MacAddr,
    xid: u32,
    message_type: u8,
    ciaddr: Ipv4Addr,
    requested_ip: Option<Ipv4Addr>,
    server_id: Option<Ipv4Addr>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(300);
    out.push(1); // BOOTREQUEST
    out.push(1); // Ethernet
    out.push(6); // hardware address length
    out.push(0); // hops
    out.extend_from_slice(&xid.to_be_bytes());
    out.extend_from_slice(&[0, 0]); // secs
    out.extend_from_slice(&0x8000u16.to_be_bytes()); // broadcast flag
    out.extend_from_slice(&ciaddr.0);
    out.extend_from_slice(&[0; 12]); // yiaddr, siaddr, giaddr
    out.extend_from_slice(&mac.0);
    out.resize(DHCP_HEADER_LEN, 0);
    out.extend_from_slice(&MAGIC_COOKIE);
    out.extend_from_slice(&[OPT_MESSAGE_TYPE, 1, message_type]);
    if let Some(ip) = requested_ip {
        out.push(OPT_REQUESTED_IP);
        out.push(4);
        out.extend_from_slice(&ip.0);
    }
    if let Some(ip) = server_id {
        out.push(OPT_SERVER_ID);
        out.push(4);
        out.extend_from_slice(&ip.0);
    }
    // Many servers tell only what they are asked for.
    const WANTED: [u8; 6] = [
        OPT_SUBNET_MASK,
        OPT_ROUTER,
        OPT_DNS,
        OPT_LEASE_TIME,
        OPT_RENEWAL_TIME,
        OPT_REBINDING_TIME,
    ];
    out.extend_from_slice(&[OPT_WANTED, WANTED.len() as u8]);
    out.extend_from_slice(&WANTED);
    out.push(OPT_END);
    // Pad to the classic 300-byte minimum BOOTP size.
    if out.len() < 300 {
        out.resize(300, 0);
    }
    out
}

/// The lease the client received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease {
    pub ip: Ipv4Addr,
    pub subnet_mask: Ipv4Addr,
    pub router: Option<Ipv4Addr>,
    pub dns: Option<Ipv4Addr>,
    pub server_id: Ipv4Addr,
    pub lease_time_ms: u64,
    /// When the lease was acknowledged (client clock, milliseconds).
    pub acquired_ms: u64,
    /// When renewal starts (T1).
    pub renew_at_ms: u64,
    /// When rebinding starts (T2).
    pub rebind_at_ms: u64,
    /// When the lease expires.
    pub expires_at_ms: u64,
}

impl Lease {
    /// True when the lease has passed its expiry time.
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }
}

/// Where the client is in the DHCP exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No lease yet; the next action is a DISCOVER.
    Init,
    /// Waiting for an OFFER after a DISCOVER.
    Selecting,
    /// Waiting for an ACK after a REQUEST.
    Requesting,
    /// Have a lease and it is valid.
    Bound,
}

/// A DHCP client for one interface.
#[derive(Debug, Clone)]
pub struct DhcpClient {
    mac: MacAddr,
    xid: u32,
    state: State,
    offered_ip: Option<Ipv4Addr>,
    offered_server: Option<Ipv4Addr>,
    requested_ip: Option<Ipv4Addr>,
    lease: Option<Lease>,
    next_xid: u32,
    last_send_ms: u64,
    retry_ms: u64,
    t1_opt: Option<u32>,
    t2_opt: Option<u32>,
}

impl DhcpClient {
    /// A new client for `mac`. `seed` starts the transaction id sequence.
    pub fn new(mac: MacAddr, seed: u32) -> Self {
        DhcpClient {
            mac,
            xid: 0,
            state: State::Init,
            offered_ip: None,
            offered_server: None,
            requested_ip: None,
            lease: None,
            next_xid: seed | 1,
            last_send_ms: 0,
            retry_ms: RETRY_MS,
            t1_opt: None,
            t2_opt: None,
        }
    }

    /// The current state.
    pub fn state(&self) -> State {
        self.state
    }

    /// The current transaction id.
    pub fn xid(&self) -> u32 {
        self.xid
    }

    /// The active lease, if bound.
    pub fn lease(&self) -> Option<Lease> {
        self.lease
    }

    fn next_id(&mut self) -> u32 {
        // xorshift keeps ids from repeating on small seeds.
        let mut x = self.next_xid;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.next_xid = x;
        x
    }

    fn discover(&mut self, now_ms: u64) -> Vec<u8> {
        self.xid = self.next_id();
        self.state = State::Selecting;
        self.last_send_ms = now_ms;
        self.retry_ms = RETRY_MS;
        build(
            self.mac,
            self.xid,
            DISCOVER,
            Ipv4Addr::UNSPECIFIED,
            None,
            None,
        )
    }

    fn request(
        &mut self,
        ip: Ipv4Addr,
        server: Ipv4Addr,
        ciaddr: Ipv4Addr,
        now_ms: u64,
    ) -> Vec<u8> {
        self.xid = self.next_id();
        self.state = State::Requesting;
        self.requested_ip = Some(ip);
        self.last_send_ms = now_ms;
        self.retry_ms = RETRY_MS;
        build(self.mac, self.xid, REQUEST, ciaddr, Some(ip), Some(server))
    }

    /// Starts a fresh discovery exchange.
    pub fn start(&mut self, now_ms: u64) -> Vec<u8> {
        self.offered_ip = None;
        self.offered_server = None;
        self.requested_ip = None;
        self.lease = None;
        self.discover(now_ms)
    }

    fn accept_ack(&mut self, msg: &DhcpMessage, now_ms: u64) -> Result<(), NetError> {
        let ip = msg.yiaddr;
        if ip.is_unspecified() {
            return Err(NetError::BadField);
        }
        let mask = msg.subnet_mask.ok_or(NetError::BadField)?;
        let server = msg
            .server_id
            .or(self.offered_server)
            .ok_or(NetError::BadField)?;
        let lease_s = msg.lease_time.unwrap_or(3600).max(1);
        let lease_ms = u64::from(lease_s) * 1000;
        let t1 = msg.renewal_time.unwrap_or(0);
        let t2 = msg.rebinding_time.unwrap_or(0);
        let renew = if t1 > 0 && t1 < lease_s {
            u64::from(t1) * 1000
        } else {
            lease_ms / 2
        };
        let rebind = if t2 > t1 && t2 < lease_s {
            u64::from(t2) * 1000
        } else {
            lease_ms / 8 * 7
        };
        self.lease = Some(Lease {
            ip,
            subnet_mask: mask,
            router: msg.router,
            dns: msg.dns,
            server_id: server,
            lease_time_ms: lease_ms,
            acquired_ms: now_ms,
            renew_at_ms: now_ms.saturating_add(renew),
            rebind_at_ms: now_ms.saturating_add(rebind),
            expires_at_ms: now_ms.saturating_add(lease_ms),
        });
        self.state = State::Bound;
        self.offered_ip = None;
        self.requested_ip = None;
        self.t1_opt = msg.renewal_time;
        self.t2_opt = msg.rebinding_time;
        self.last_send_ms = now_ms;
        self.retry_ms = RETRY_MS;
        Ok(())
    }

    /// Handles a received DHCP message. Returns the next message to send,
    /// if the exchange needs one.
    pub fn receive(&mut self, packet: &[u8], now_ms: u64) -> Result<Option<Vec<u8>>, NetError> {
        let msg = parse(packet)?;
        if msg.op != 2 {
            return Err(NetError::BadField);
        }
        if msg.xid != self.xid {
            return Err(NetError::BadField);
        }
        if self.mac != MacAddr::ZERO && msg.chaddr != self.mac && msg.chaddr != MacAddr::ZERO {
            return Err(NetError::BadField);
        }
        let msg_type = msg.message_type.ok_or(NetError::BadField)?;
        match (self.state, msg_type) {
            (State::Selecting, OFFER) => {
                if msg.yiaddr.is_unspecified() {
                    return Err(NetError::BadField);
                }
                let server = msg.server_id.ok_or(NetError::BadField)?;
                self.offered_ip = Some(msg.yiaddr);
                self.offered_server = Some(server);
                Ok(Some(self.request(
                    msg.yiaddr,
                    server,
                    Ipv4Addr::UNSPECIFIED,
                    now_ms,
                )))
            }
            (State::Requesting, ACK) => {
                if let Some(want) = self.requested_ip
                    && msg.yiaddr != want
                    && msg.yiaddr != Ipv4Addr::UNSPECIFIED
                {
                    return Err(NetError::BadField);
                }
                self.accept_ack(&msg, now_ms)?;
                Ok(None)
            }
            (State::Requesting, NAK) => {
                // The server refused the request: start over from Init.
                self.state = State::Init;
                self.offered_ip = None;
                self.requested_ip = None;
                self.lease = None;
                Ok(None)
            }
            (State::Bound, ACK) => {
                // Renewal or rebinding answer (xid matches the renew request).
                self.accept_ack(&msg, now_ms)?;
                Ok(None)
            }
            (State::Bound, NAK) => {
                self.lease = None;
                self.state = State::Init;
                self.offered_ip = None;
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// Advances timers. Returns a packet to send when a retry is due, a
    /// renewal/rebinding request is due, or `None`.
    ///
    /// Call [`DhcpClient::start`] once before the first `tick`.
    pub fn tick(&mut self, now_ms: u64) -> Option<Vec<u8>> {
        match self.state {
            State::Selecting | State::Requesting => {
                if now_ms.saturating_sub(self.last_send_ms) < self.retry_ms {
                    return None;
                }
                self.retry_ms = (self.retry_ms * 2).min(MAX_RETRY_MS);
                self.last_send_ms = now_ms;
                if self.state == State::Selecting {
                    Some(build(
                        self.mac,
                        self.xid,
                        DISCOVER,
                        Ipv4Addr::UNSPECIFIED,
                        None,
                        None,
                    ))
                } else {
                    let ip = self.requested_ip?;
                    let server = self.offered_server.unwrap_or(msg_server_fallback());
                    Some(build(
                        self.mac,
                        self.xid,
                        REQUEST,
                        Ipv4Addr::UNSPECIFIED,
                        Some(ip),
                        Some(server),
                    ))
                }
            }
            State::Bound => {
                let lease = self.lease?;
                if now_ms >= lease.expires_at_ms {
                    self.lease = None;
                    self.state = State::Init;
                    return Some(self.start(now_ms));
                }
                // Renew at T1 and rebind at T2; both are a REQUEST carrying
                // the leased address in ciaddr.
                let due = if now_ms >= lease.rebind_at_ms {
                    lease.rebind_at_ms
                } else if now_ms >= lease.renew_at_ms {
                    lease.renew_at_ms
                } else {
                    return None;
                };
                if self.last_send_ms < due {
                    // First request of this renewal/rebinding window.
                    self.xid = self.next_id();
                    self.requested_ip = Some(lease.ip);
                    self.last_send_ms = now_ms;
                    self.retry_ms = RETRY_MS;
                    return Some(build(self.mac, self.xid, REQUEST, lease.ip, None, None));
                }
                if now_ms.saturating_sub(self.last_send_ms) < self.retry_ms {
                    return None;
                }
                // Retransmit with the same transaction id and backoff.
                self.retry_ms = (self.retry_ms * 2).min(MAX_RETRY_MS);
                self.last_send_ms = now_ms;
                Some(build(self.mac, self.xid, REQUEST, lease.ip, None, None))
            }
            State::Init => Some(self.start(now_ms)),
        }
    }

    /// The configured options the stack last saw (renewal hints).
    pub fn renewal_hints(&self) -> (Option<u32>, Option<u32>) {
        (self.t1_opt, self.t2_opt)
    }
}

/// Fallback when a retry has no recorded server id (should not happen after
/// an OFFER, because the offer carries option 54).
fn msg_server_fallback() -> Ipv4Addr {
    Ipv4Addr::new(255, 255, 255, 255)
}
