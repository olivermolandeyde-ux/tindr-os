// SPDX-License-Identifier: Apache-2.0
//! M13 network integration: the kernel owns the `zelqa-net` stack, runs the
//! DHCPv4 bring-up, frames IP packets on Ethernet and exchanges raw frames with
//! the user-space virtio-net driver. Tasks reach the stack through socket
//! syscalls (`SYS_SOCK_*`), with one socket table per Task.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use crate::sync::SpinLock;
use zelqa_net::addr::{IpAddr, Ipv4Addr, MacAddr, SocketAddr};
use zelqa_net::arp::{self, ArpCache, DEFAULT_TTL_MS, OP_REQUEST};
use zelqa_net::dhcp::DhcpClient;
use zelqa_net::eth::{self, ETHERTYPE_ARP, ETHERTYPE_IPV4};
use zelqa_net::ipv4;
use zelqa_net::socket::{Handle, MAX_SOCKETS, SockError, SocketKind, SocketTable};
use zelqa_net::udp;
use zelqa_sched::{
    ERR_AGAIN, ERR_BAD_HANDLE, ERR_BUSY, ERR_DENIED, ERR_FAULT, ERR_NET, ERR_NOMEM, SYS_NET_INFO,
    SYS_NET_OPEN, SYS_NET_RX, SYS_NET_TX, SYS_SOCK_BIND, SYS_SOCK_CLOSE, SYS_SOCK_CONNECT,
    SYS_SOCK_OPEN, SYS_SOCK_POLL, SYS_SOCK_RECV, SYS_SOCK_SEND,
};

/// Largest Ethernet frame the driver side buffer holds.
const MAX_FRAME: usize = 2048;
/// Largest user buffer copied in or out by a socket syscall.
const MAX_IO: usize = 64 * 1024;
/// Tasks that can own a socket table at once.
const MAX_TABLES: usize = 8;
/// IP packets waiting for ARP resolution.
const MAX_ARP_WAIT: usize = 16;
/// Outgoing Ethernet frames queued for the driver.
const MAX_TX: usize = 64;
/// How often an unresolved ARP request is repeated.
const ARP_RETRY_MS: u64 = 250;
const DHCP_CLIENT_PORT: u16 = 68;
const DHCP_SERVER_PORT: u16 = 67;

#[derive(Clone, Copy)]
struct Config {
    ip: Ipv4Addr,
    mask: Ipv4Addr,
    router: Option<Ipv4Addr>,
    dns: Option<Ipv4Addr>,
}

struct NetState {
    mac: MacAddr,
    arp: ArpCache,
    dhcp: DhcpClient,
    config: Option<Config>,
    tx: VecDeque<Vec<u8>>,
    arp_wait: Vec<(Ipv4Addr, Vec<u8>)>,
    arp_sent: Vec<(Ipv4Addr, u64)>,
    tables: Vec<(u32, SocketTable)>,
    /// The Task that owns the NIC frame pump (SYS_NET_RX/SYS_NET_TX).
    nic_owner: Option<u32>,
    ip_id: u16,
}

static NET: SpinLock<Option<NetState>> = SpinLock::new(None);

fn now_ms() -> u64 {
    crate::time::now() / 1_000_000
}

fn sock_error(e: SockError) -> u64 {
    match e {
        SockError::BadHandle => ERR_BAD_HANDLE,
        SockError::TooMany => ERR_NOMEM,
        SockError::AddrInUse => ERR_BUSY,
        SockError::WouldBlock => ERR_AGAIN,
        SockError::Closed
        | SockError::Refused
        | SockError::NotConnected
        | SockError::BadArg
        | SockError::Net(_) => ERR_NET,
    }
}

fn copy_in(ptr: u64, len: u64) -> Result<Vec<u8>, u64> {
    if len > MAX_IO as u64 || (len > 0 && !crate::paging::user_range_ok(ptr, len)) {
        return Err(ERR_FAULT);
    }
    let len = len as usize;
    let mut buf = vec![0u8; len];
    if len > 0 && !crate::arch::user_copy(buf.as_mut_ptr(), ptr as *const u8, len) {
        return Err(ERR_FAULT);
    }
    Ok(buf)
}

fn copy_out(ptr: u64, bytes: &[u8]) -> Result<(), u64> {
    if !bytes.is_empty()
        && (bytes.len() > MAX_IO
            || !crate::paging::user_range_ok(ptr, bytes.len() as u64)
            || !crate::paging::user_writable(ptr, bytes.len() as u64))
    {
        return Err(ERR_FAULT);
    }
    if !bytes.is_empty() && !crate::arch::user_copy(ptr as *mut u8, bytes.as_ptr(), bytes.len()) {
        return Err(ERR_FAULT);
    }
    Ok(())
}

fn dhcp_seed(mac: MacAddr, now: u64) -> u32 {
    ((now as u32) ^ (mac.0[4] as u32) << 8 ^ mac.0[5] as u32 ^ 0x5a17_3c9d) | 1
}

impl NetState {
    fn new(mac: MacAddr, now: u64) -> Self {
        NetState {
            mac,
            arp: ArpCache::new(DEFAULT_TTL_MS),
            dhcp: DhcpClient::new(mac, dhcp_seed(mac, now)),
            config: None,
            tx: VecDeque::new(),
            arp_wait: Vec::new(),
            arp_sent: Vec::new(),
            tables: Vec::new(),
            nic_owner: None,
            ip_id: 1,
        }
    }

    fn our_ip(&self) -> Ipv4Addr {
        self.config.map(|c| c.ip).unwrap_or(Ipv4Addr::UNSPECIFIED)
    }

    fn push_tx(&mut self, frame: Vec<u8>) {
        if self.tx.len() >= MAX_TX {
            let _ = self.tx.pop_front();
        }
        self.tx.push_back(frame);
    }

    fn send_eth_ip(&mut self, dst_mac: MacAddr, packet: &[u8]) {
        let mut frame = Vec::with_capacity(eth::ETH_HEADER_LEN + packet.len());
        eth::build(&mut frame, dst_mac, self.mac, ETHERTYPE_IPV4, packet);
        self.push_tx(frame);
    }

    fn send_dhcp(&mut self, msg: &[u8]) {
        let mut udp_bytes = Vec::new();
        if udp::build_v4(
            &mut udp_bytes,
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            DHCP_CLIENT_PORT,
            DHCP_SERVER_PORT,
            msg,
        )
        .is_err()
        {
            return;
        }
        let mut packet = Vec::new();
        let id = self.ip_id;
        self.ip_id = self.ip_id.wrapping_add(1);
        if ipv4::build(
            &mut packet,
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            ipv4::PROTO_UDP,
            64,
            id,
            &udp_bytes,
        )
        .is_err()
        {
            return;
        }
        self.send_eth_ip(MacAddr::BROADCAST, &packet);
    }

    fn send_arp_request(&mut self, target: Ipv4Addr, now: u64) {
        let our = self.our_ip();
        if our.is_unspecified() {
            return;
        }
        let mut payload = Vec::new();
        arp::request(&mut payload, self.mac, our, target);
        let mut frame = Vec::new();
        eth::build(
            &mut frame,
            MacAddr::BROADCAST,
            self.mac,
            ETHERTYPE_ARP,
            &payload,
        );
        self.push_tx(frame);
        if let Some(entry) = self.arp_sent.iter_mut().find(|(ip, _)| *ip == target) {
            entry.1 = now;
        } else if self.arp_sent.len() < MAX_ARP_WAIT {
            self.arp_sent.push((target, now));
        }
    }

    fn flush_arp(&mut self, ip: Ipv4Addr, mac: MacAddr, now: u64) {
        let mut waiting = core::mem::take(&mut self.arp_wait);
        let mut kept = Vec::new();
        for (dst, packet) in waiting.drain(..) {
            if dst == ip {
                self.send_eth_ip(mac, &packet);
            } else {
                kept.push((dst, packet));
            }
        }
        self.arp_wait = kept;
        self.arp_sent.retain(|(target, _)| *target != ip);
        let _ = now;
    }

    fn send_ip(&mut self, packet: Vec<u8>, now: u64) {
        let Ok(ip) = ipv4::parse(&packet) else {
            return;
        };
        let mut dst = ip.dst;
        if dst.is_broadcast() || dst.is_multicast() {
            self.send_eth_ip(MacAddr::BROADCAST, &packet);
            return;
        }
        if let Some(cfg) = self.config {
            if ipv4::is_broadcast_for(cfg.ip, cfg.mask, dst) {
                self.send_eth_ip(MacAddr::BROADCAST, &packet);
                return;
            }
            // From here on it is about who takes it next, which is the router for all
            // that is not on this net.
            dst = ipv4::next_hop(cfg.ip, cfg.mask, cfg.router, dst);
        }
        if let Some(mac) = self.arp.lookup(dst, now) {
            self.send_eth_ip(mac, &packet);
            return;
        }
        if self.arp_wait.len() >= MAX_ARP_WAIT {
            let _ = self.arp_wait.remove(0);
        }
        self.arp_wait.push((dst, packet));
        let recent = self
            .arp_sent
            .iter()
            .any(|(target, sent)| *target == dst && now.saturating_sub(*sent) < ARP_RETRY_MS);
        if !recent {
            self.send_arp_request(dst, now);
        }
    }

    fn pump_tables(&mut self, now: u64) {
        let mut packets: Vec<Vec<u8>> = Vec::new();
        for (_, table) in self.tables.iter_mut() {
            table.tick(now);
            packets.extend(table.take_packets());
        }
        for packet in packets {
            self.send_ip(packet, now);
        }
    }

    fn adopt_lease(&mut self, now: u64) {
        if self.config.is_none()
            && let Some(lease) = self.dhcp.lease()
        {
            // M14 T5: a DHCP lease (MAC plus assigned addresses and time) is
            // fresh entropy for ASLR and later `SYS_RANDOM` calls.
            let mut material = [0u8; 32];
            material[0..6].copy_from_slice(&self.mac.0);
            material[6..10].copy_from_slice(&lease.ip.octets());
            material[10..14].copy_from_slice(&lease.subnet_mask.octets());
            material[14..18].copy_from_slice(&lease.router.map(|a| a.octets()).unwrap_or([0; 4]));
            material[18..22].copy_from_slice(&lease.dns.map(|a| a.octets()).unwrap_or([0; 4]));
            material[22..30].copy_from_slice(&now.to_le_bytes());
            crate::rng::reseed(&material);
            // Said once, so that a user can see whether there is a network.
            let [a, b, c, d] = lease.ip.octets();
            crate::kprintln!("net: this machine is {a}.{b}.{c}.{d}");
            self.config = Some(Config {
                ip: lease.ip,
                mask: lease.subnet_mask,
                router: lease.router,
                // Nobody named: a router at home most often knows the names itself.
                dns: lease.dns.or(lease.router),
            });
        }
        let _ = now;
    }

    fn tick(&mut self, now: u64) {
        if let Some(msg) = self.dhcp.tick(now) {
            self.send_dhcp(&msg);
        }
        self.adopt_lease(now);
        if !self.arp_wait.is_empty() {
            let mut due: Vec<Ipv4Addr> = Vec::new();
            for (dst, _) in &self.arp_wait {
                if !due.contains(dst) {
                    due.push(*dst);
                }
            }
            for dst in due {
                let recent = self.arp_sent.iter().any(|(target, sent)| {
                    *target == dst && now.saturating_sub(*sent) < ARP_RETRY_MS
                });
                if !recent {
                    self.send_arp_request(dst, now);
                }
            }
        }
        self.pump_tables(now);
    }

    fn on_arp(&mut self, payload: &[u8], now: u64) {
        let Ok(p) = arp::parse(payload) else {
            return;
        };
        if !p.sender_ip.is_unspecified() && p.sender_mac != MacAddr::ZERO {
            self.arp.insert(p.sender_ip, p.sender_mac, now);
            self.flush_arp(p.sender_ip, p.sender_mac, now);
        }
        if p.operation == OP_REQUEST {
            let our = self.our_ip();
            if !our.is_unspecified() && p.target_ip == our {
                let mut reply = Vec::new();
                arp::reply(&mut reply, self.mac, our, p.sender_mac, p.sender_ip);
                let mut frame = Vec::new();
                eth::build(&mut frame, p.sender_mac, self.mac, ETHERTYPE_ARP, &reply);
                self.push_tx(frame);
            }
        }
    }

    fn on_udp(&mut self, src: Ipv4Addr, dst: Ipv4Addr, segment: &[u8], now: u64) -> bool {
        let Ok(datagram) = udp::parse_v4(src, dst, segment) else {
            return false;
        };
        if datagram.dst_port == DHCP_CLIENT_PORT && datagram.src_port == DHCP_SERVER_PORT {
            match self.dhcp.receive(datagram.payload, now) {
                Ok(Some(reply)) => self.send_dhcp(&reply),
                Ok(None) => {}
                Err(_) => {}
            }
            self.adopt_lease(now);
            return true;
        }
        false
    }

    fn on_frame(&mut self, frame: &[u8], now: u64) {
        let Ok(ethf) = eth::parse(frame) else {
            return;
        };
        if ethf.dst != self.mac && !ethf.dst.is_broadcast() && !ethf.dst.is_multicast() {
            return;
        }
        match ethf.ethertype {
            ETHERTYPE_ARP => self.on_arp(ethf.payload, now),
            ETHERTYPE_IPV4 => {
                let Ok(ip) = ipv4::parse(ethf.payload) else {
                    return;
                };
                if ip.protocol == ipv4::PROTO_UDP {
                    // What comes from afar has the router's address on this net.
                    let near = self
                        .config
                        .is_some_and(|c| ipv4::is_near(c.ip, c.mask, ip.src));
                    if near && ethf.src != MacAddr::ZERO {
                        self.arp.insert(ip.src, ethf.src, now);
                        self.flush_arp(ip.src, ethf.src, now);
                    }
                    if self.on_udp(ip.src, ip.dst, ip.payload, now) {
                        return;
                    }
                }
                if self
                    .config
                    .is_some_and(|cfg| ip.dst == cfg.ip || ip.dst.is_broadcast())
                {
                    for (_, table) in self.tables.iter_mut() {
                        table.on_packet(ethf.payload, now);
                    }
                    self.pump_tables(now);
                }
            }
            _ => {}
        }
    }

    fn table_for_task(&mut self, task: u32, now: u64) -> Result<&mut SocketTable, SockError> {
        let ip = self.config.map(|c| c.ip).unwrap_or(Ipv4Addr::UNSPECIFIED);
        let seed = ((now as u32) ^ task.wrapping_mul(0x9e37_79b9)) | 1;
        if !self.tables.iter().any(|(t, _)| *t == task) {
            if self.tables.len() >= MAX_TABLES {
                return Err(SockError::TooMany);
            }
            self.tables
                .push((task, SocketTable::new(IpAddr::V4(ip), seed)));
        }
        self.tables
            .iter_mut()
            .find(|(t, _)| *t == task)
            .map(|(_, tb)| tb)
            .ok_or(SockError::TooMany)
    }

    fn existing_table_mut(&mut self, task: u32) -> Result<&mut SocketTable, SockError> {
        self.tables
            .iter_mut()
            .find(|(t, _)| *t == task)
            .map(|(_, tb)| tb)
            .ok_or(SockError::BadHandle)
    }
}

/// Socket objects encode the owner Task in the high bits and the table slot in
/// the low byte. The kernel uses the object id for Task-local ownership checks.
fn socket_object_id(task: u32, slot: u32) -> u32 {
    (task << 8) | (slot & 0xff)
}

fn socket_slot_for_task(task: u32, object_id: u32) -> Result<Handle, u64> {
    if object_id >> 8 != task {
        return Err(ERR_DENIED);
    }
    let slot = object_id & 0xff;
    if (slot as usize) >= MAX_SOCKETS {
        return Err(ERR_BAD_HANDLE);
    }
    Ok(Handle(slot))
}

fn resolve_socket(world: &crate::ipc::World, task: u32, raw: u64) -> Result<Handle, u64> {
    let id = crate::ipc::net_lookup_socket(world, task, raw)?;
    socket_slot_for_task(task, id)
}

/// True when `ptr..ptr+len` is a writable user buffer of bounded size.
fn user_out_ok(ptr: u64, len: usize) -> bool {
    if len > MAX_IO {
        return false;
    }
    len == 0
        || (crate::paging::user_range_ok(ptr, len as u64)
            && crate::paging::user_writable(ptr, len as u64))
}

/// Closes one socket object and flushes any FIN/RST it queued. Called when a
/// socket capability is closed either with SYS_SOCK_CLOSE/SYS_CLOSE or when a
/// Task ends and its Ledger is closed.
pub fn close_socket_object(object_id: u32) {
    let owner = object_id >> 8;
    let slot = object_id & 0xff;
    if (slot as usize) >= MAX_SOCKETS {
        return;
    }
    let now = now_ms();
    let mut guard = NET.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let Some(pos) = state.tables.iter().position(|(t, _)| *t == owner) else {
        return;
    };
    let packets = {
        let table = &mut state.tables[pos].1;
        let _ = table.close(Handle(slot));
        table.take_packets()
    };
    for packet in packets {
        state.send_ip(packet, now);
    }
}

/// Registers the calling Task as the NIC frame pump and starts DHCPv4
/// discovery. Only one Task may own the NIC at a time.
pub fn on_nic_open(task: u32, mac: MacAddr) -> u64 {
    let now = now_ms();
    let mut guard = NET.lock();
    if let Some(state) = guard.as_mut() {
        if matches!(state.nic_owner, Some(owner) if owner != task) {
            return ERR_BUSY;
        }
        // It may be another network than last time: the address there is asked for anew.
        state.nic_owner = Some(task);
        state.mac = mac;
        state.arp = ArpCache::new(DEFAULT_TTL_MS);
        state.config = None;
        state.tx.clear();
        state.dhcp = DhcpClient::new(mac, dhcp_seed(mac, now));
        let first = state.dhcp.start(now);
        state.send_dhcp(&first);
        return 0;
    }
    let mut state = NetState::new(mac, now);
    state.nic_owner = Some(task);
    let first = state.dhcp.start(now);
    state.send_dhcp(&first);
    *guard = Some(state);
    0
}

/// Dispatches the M13 network and socket syscalls. Socket handles are Ledger
/// capabilities in the calling Task; raw NIC syscalls are limited to its owner.
pub fn syscall(
    world: &mut crate::ipc::World,
    task: u32,
    num: u64,
    a0: u64,
    a1: u64,
    a2: u64,
    _a3: u64,
) -> u64 {
    match num {
        SYS_NET_OPEN => {
            let bytes = match copy_in(a0, 6) {
                Ok(b) => b,
                Err(rc) => return rc,
            };
            let Ok(mac) = <[u8; 6]>::try_from(bytes.as_slice()) else {
                return ERR_FAULT;
            };
            on_nic_open(task, MacAddr(mac))
        }
        SYS_NET_RX => {
            let frame = if a1 == 0 {
                Vec::new()
            } else {
                match copy_in(a0, a1.min(MAX_FRAME as u64)) {
                    Ok(f) => f,
                    Err(rc) => return rc,
                }
            };
            let now = now_ms();
            let mut guard = NET.lock();
            let Some(state) = guard.as_mut() else {
                return ERR_NET;
            };
            if state.nic_owner != Some(task) {
                return ERR_DENIED;
            }
            if !frame.is_empty() {
                state.on_frame(&frame, now);
            }
            state.tick(now);
            0
        }
        SYS_NET_TX => {
            // Validate the destination buffer before removing a frame so a bad
            // pointer never loses queued packets.
            let mut guard = NET.lock();
            let Some(state) = guard.as_mut() else {
                return ERR_AGAIN;
            };
            if state.nic_owner != Some(task) {
                return ERR_DENIED;
            }
            let Some(frame) = state.tx.front() else {
                return ERR_AGAIN;
            };
            if frame.len() > a1 as usize || !user_out_ok(a0, frame.len()) {
                return ERR_FAULT;
            }
            let frame = state.tx.pop_front().expect("front was just checked");
            drop(guard);
            match copy_out(a0, &frame) {
                Ok(()) => frame.len() as u64,
                Err(rc) => {
                    let mut guard = NET.lock();
                    if let Some(state) = guard.as_mut()
                        && state.tx.len() < MAX_TX
                    {
                        state.tx.push_front(frame);
                    }
                    rc
                }
            }
        }
        SYS_NET_INFO => {
            let now = now_ms();
            let mut guard = NET.lock();
            if let Some(state) = guard.as_mut() {
                state.adopt_lease(now);
            }
            let Some(state) = guard.as_ref() else {
                return ERR_AGAIN;
            };
            let Some(cfg) = state.config else {
                return ERR_AGAIN;
            };
            let mut out = [0u8; 16];
            out[0..4].copy_from_slice(&cfg.ip.0);
            out[4..8].copy_from_slice(&cfg.mask.0);
            out[8..12].copy_from_slice(&cfg.router.unwrap_or(Ipv4Addr::UNSPECIFIED).0);
            out[12..16].copy_from_slice(&cfg.dns.unwrap_or(Ipv4Addr::UNSPECIFIED).0);
            drop(guard);
            match copy_out(a0, &out) {
                Ok(()) => 0,
                Err(rc) => rc,
            }
        }
        SYS_SOCK_OPEN => {
            let kind = match a0 {
                0 => SocketKind::Udp,
                1 => SocketKind::Tcp,
                _ => return ERR_FAULT,
            };
            if !crate::ipc::sandbox_net_allowed(world, task, a0) {
                return ERR_DENIED;
            }
            let now = now_ms();
            let mut guard = NET.lock();
            let Some(state) = guard.as_mut() else {
                return ERR_AGAIN;
            };
            if state.config.is_none() {
                return ERR_AGAIN;
            }
            let handle = match state.table_for_task(task, now).and_then(|t| t.open(kind)) {
                Ok(h) => h,
                Err(e) => return sock_error(e),
            };
            let object_id = socket_object_id(task, handle.0);
            match crate::ipc::net_mint_socket(world, task, object_id) {
                Ok(raw) => raw,
                Err(rc) => {
                    if let Some(state) = guard.as_mut() {
                        let _ = state.existing_table_mut(task).and_then(|t| t.close(handle));
                    }
                    rc
                }
            }
        }
        SYS_SOCK_BIND => {
            let h = match resolve_socket(world, task, a0) {
                Ok(h) => h,
                Err(rc) => return rc,
            };
            if a1 > u64::from(u16::MAX) {
                return ERR_FAULT;
            }
            let mut guard = NET.lock();
            let Some(state) = guard.as_mut() else {
                return ERR_AGAIN;
            };
            let Some(ip) = state.config.map(|c| c.ip) else {
                return ERR_AGAIN;
            };
            let table = match state.existing_table_mut(task) {
                Ok(t) => t,
                Err(e) => return sock_error(e),
            };
            match table.bind(h, SocketAddr::v4(ip, a1 as u16)) {
                Ok(()) => 0,
                Err(e) => sock_error(e),
            }
        }
        SYS_SOCK_CONNECT => {
            let h = match resolve_socket(world, task, a0) {
                Ok(h) => h,
                Err(rc) => return rc,
            };
            if a2 > u64::from(u16::MAX) {
                return ERR_FAULT;
            }
            let remote = SocketAddr::v4(Ipv4Addr::from_u32(a1 as u32), a2 as u16);
            let now = now_ms();
            let mut guard = NET.lock();
            let Some(state) = guard.as_mut() else {
                return ERR_AGAIN;
            };
            if state.config.is_none() {
                return ERR_AGAIN;
            }
            let result = {
                let table = match state.existing_table_mut(task) {
                    Ok(t) => t,
                    Err(e) => return sock_error(e),
                };
                table.connect(h, remote)
            };
            match result {
                Ok(()) => {
                    state.pump_tables(now);
                    0
                }
                Err(e) => sock_error(e),
            }
        }
        SYS_SOCK_SEND => {
            let h = match resolve_socket(world, task, a0) {
                Ok(h) => h,
                Err(rc) => return rc,
            };
            if a2 > MAX_IO as u64 {
                return ERR_FAULT;
            }
            let data = match copy_in(a1, a2) {
                Ok(d) => d,
                Err(rc) => return rc,
            };
            let now = now_ms();
            let mut guard = NET.lock();
            let Some(state) = guard.as_mut() else {
                return ERR_AGAIN;
            };
            if state.config.is_none() {
                return ERR_AGAIN;
            }
            let result = {
                let table = match state.existing_table_mut(task) {
                    Ok(t) => t,
                    Err(e) => return sock_error(e),
                };
                table.send(h, &data)
            };
            match result {
                Ok(n) => {
                    state.pump_tables(now);
                    n as u64
                }
                Err(e) => sock_error(e),
            }
        }
        SYS_SOCK_RECV => {
            let h = match resolve_socket(world, task, a0) {
                Ok(h) => h,
                Err(rc) => return rc,
            };
            if a2 == 0 {
                return ERR_FAULT;
            }
            let cap = (a2 as usize).min(MAX_IO);
            let now = now_ms();
            let mut buf = vec![0u8; cap];
            let result = {
                let mut guard = NET.lock();
                let Some(state) = guard.as_mut() else {
                    return ERR_AGAIN;
                };
                if state.config.is_none() {
                    return ERR_AGAIN;
                }
                let r = {
                    let table = match state.existing_table_mut(task) {
                        Ok(t) => t,
                        Err(e) => return sock_error(e),
                    };
                    table.recv(h, &mut buf)
                };
                if r.is_ok() {
                    state.pump_tables(now);
                }
                r
            };
            match result {
                Ok(n) => match copy_out(a1, &buf[..n]) {
                    Ok(()) => n as u64,
                    Err(rc) => rc,
                },
                Err(e) => sock_error(e),
            }
        }
        SYS_SOCK_CLOSE => {
            if let Err(rc) = resolve_socket(world, task, a0) {
                return rc;
            }
            match crate::ipc::net_close_socket(world, task, a0) {
                Ok(()) => 0,
                Err(rc) => rc,
            }
        }
        SYS_SOCK_POLL => {
            let h = match resolve_socket(world, task, a0) {
                Ok(h) => h,
                Err(rc) => return rc,
            };
            let mut guard = NET.lock();
            let Some(state) = guard.as_mut() else {
                return ERR_AGAIN;
            };
            if state.config.is_none() {
                return ERR_AGAIN;
            }
            let result = {
                let table = match state.existing_table_mut(task) {
                    Ok(t) => t,
                    Err(e) => return sock_error(e),
                };
                table.poll(h)
            };
            match result {
                Ok(events) => u64::from(events.0),
                Err(e) => sock_error(e),
            }
        }
        _ => ERR_FAULT,
    }
}

/// Closes every socket a Task still owns when the Task ends and flushes the
/// resulting FIN/RST packets so peers learn the connections are gone.
pub fn on_task_end(task: u32) {
    let now = now_ms();
    let mut guard = NET.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    if state.nic_owner == Some(task) {
        state.nic_owner = None;
    }
    let Some(pos) = state.tables.iter().position(|(t, _)| *t == task) else {
        return;
    };
    let (_, mut table) = state.tables.remove(pos);
    let packets = table.close_all();
    for packet in packets {
        state.send_ip(packet, now);
    }
}
