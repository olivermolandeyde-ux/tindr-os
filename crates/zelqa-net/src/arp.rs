// SPDX-License-Identifier: Apache-2.0
//! ARP for Ethernet/IPv4 (RFC 826) and a small expiry cache.

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::{Ipv4Addr, MacAddr};

/// Length of an ARP packet for Ethernet/IPv4.
pub const ARP_LEN: usize = 28;
/// Number of entries the cache holds.
pub const CACHE_CAPACITY: usize = 16;
/// Default cache lifetime in milliseconds (five minutes).
pub const DEFAULT_TTL_MS: u64 = 300_000;

/// ARP operation codes.
pub const OP_REQUEST: u16 = 1;
pub const OP_REPLY: u16 = 2;

/// A parsed ARP packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArpPacket {
    pub operation: u16,
    pub sender_mac: MacAddr,
    pub sender_ip: Ipv4Addr,
    pub target_mac: MacAddr,
    pub target_ip: Ipv4Addr,
}

/// Parses an ARP packet for Ethernet (htype 1) and IPv4 (ptype 0x0800).
/// Returns `BadField` for other hardware or protocol types and for operations
/// other than request and reply.
pub fn parse(packet: &[u8]) -> Result<ArpPacket, NetError> {
    if packet.len() < ARP_LEN {
        return Err(NetError::Short);
    }
    let htype = u16::from_be_bytes([packet[0], packet[1]]);
    let ptype = u16::from_be_bytes([packet[2], packet[3]]);
    let hlen = packet[4];
    let plen = packet[5];
    let operation = u16::from_be_bytes([packet[6], packet[7]]);
    if htype != 1 || ptype != 0x0800 || hlen != 6 || plen != 4 {
        return Err(NetError::BadField);
    }
    if operation != OP_REQUEST && operation != OP_REPLY {
        return Err(NetError::BadField);
    }
    let mut sm = [0u8; 6];
    let mut tm = [0u8; 6];
    let mut si = [0u8; 4];
    let mut ti = [0u8; 4];
    sm.copy_from_slice(&packet[8..14]);
    si.copy_from_slice(&packet[14..18]);
    tm.copy_from_slice(&packet[18..24]);
    ti.copy_from_slice(&packet[24..28]);
    Ok(ArpPacket {
        operation,
        sender_mac: MacAddr(sm),
        sender_ip: Ipv4Addr(si),
        target_mac: MacAddr(tm),
        target_ip: Ipv4Addr(ti),
    })
}

/// Appends a 28-byte ARP packet to `out`.
pub fn build(out: &mut Vec<u8>, packet: &ArpPacket) {
    out.extend_from_slice(&[0, 1, 0x08, 0x00, 6, 4]);
    out.extend_from_slice(&packet.operation.to_be_bytes());
    out.extend_from_slice(&packet.sender_mac.0);
    out.extend_from_slice(&packet.sender_ip.0);
    out.extend_from_slice(&packet.target_mac.0);
    out.extend_from_slice(&packet.target_ip.0);
}

/// Builds an ARP request asking who has `target_ip` (broadcast, unknown MAC).
pub fn request(out: &mut Vec<u8>, sender_mac: MacAddr, sender_ip: Ipv4Addr, target_ip: Ipv4Addr) {
    let p = ArpPacket {
        operation: OP_REQUEST,
        sender_mac,
        sender_ip,
        target_mac: MacAddr::ZERO,
        target_ip,
    };
    build(out, &p);
}

/// Builds an ARP reply for `target_mac`/`target_ip`.
pub fn reply(
    out: &mut Vec<u8>,
    sender_mac: MacAddr,
    sender_ip: Ipv4Addr,
    target_mac: MacAddr,
    target_ip: Ipv4Addr,
) {
    let p = ArpPacket {
        operation: OP_REPLY,
        sender_mac,
        sender_ip,
        target_mac,
        target_ip,
    };
    build(out, &p);
}

/// One cached mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    ip: Ipv4Addr,
    mac: MacAddr,
    expires_ms: u64,
}

/// A fixed-size ARP cache. Expired entries are ignored on lookup and are
/// reused first when a new mapping arrives; when the cache is full, inserting
/// another mapping evicts the entry that expires first.
#[derive(Debug, Clone)]
pub struct ArpCache {
    entries: [Option<Entry>; CACHE_CAPACITY],
    ttl_ms: u64,
    /// Counters useful for tests and diagnostics.
    pub hits: u32,
    pub misses: u32,
}

impl Default for ArpCache {
    fn default() -> Self {
        Self::new(DEFAULT_TTL_MS)
    }
}

impl ArpCache {
    /// An empty cache with the given lifetime for new entries.
    pub fn new(ttl_ms: u64) -> Self {
        ArpCache {
            entries: [None; CACHE_CAPACITY],
            ttl_ms,
            hits: 0,
            misses: 0,
        }
    }

    /// Inserts or refreshes a mapping.
    pub fn insert(&mut self, ip: Ipv4Addr, mac: MacAddr, now_ms: u64) {
        let expires_ms = now_ms.saturating_add(self.ttl_ms);
        let mut oldest: Option<(usize, u64)> = None;
        let mut free: Option<usize> = None;
        for (i, slot) in self.entries.iter().enumerate() {
            match slot {
                Some(e) if e.ip == ip => {
                    self.entries[i] = Some(Entry {
                        ip,
                        mac,
                        expires_ms,
                    });
                    return;
                }
                Some(e) => {
                    if e.expires_ms <= now_ms && free.is_none() {
                        free = Some(i);
                    }
                    if oldest.is_none_or(|(_, t)| e.expires_ms < t) {
                        oldest = Some((i, e.expires_ms));
                    }
                }
                None => {
                    if free.is_none() {
                        free = Some(i);
                    }
                }
            }
        }
        let at = free.or(oldest.map(|(i, _)| i)).unwrap_or(0);
        self.entries[at] = Some(Entry {
            ip,
            mac,
            expires_ms,
        });
    }

    /// Looks up a mapping, dropping an expired entry if that is the only match.
    pub fn lookup(&mut self, ip: Ipv4Addr, now_ms: u64) -> Option<MacAddr> {
        for (i, slot) in self.entries.iter().enumerate() {
            if let Some(e) = *slot
                && e.ip == ip
            {
                if e.expires_ms <= now_ms {
                    self.entries[i] = None;
                    self.misses = self.misses.saturating_add(1);
                    return None;
                }
                self.hits = self.hits.saturating_add(1);
                return Some(e.mac);
            }
        }
        self.misses = self.misses.saturating_add(1);
        None
    }

    /// Number of live entries at `now_ms`.
    pub fn len(&self, now_ms: u64) -> usize {
        self.entries
            .iter()
            .filter(|s| s.is_some_and(|e| e.expires_ms > now_ms))
            .count()
    }

    /// True when no live entries exist at `now_ms`.
    pub fn is_empty(&self, now_ms: u64) -> bool {
        self.len(now_ms) == 0
    }

    /// Removes every entry.
    pub fn clear(&mut self) {
        self.entries = [None; CACHE_CAPACITY];
    }
}
