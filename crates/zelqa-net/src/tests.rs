// SPDX-License-Identifier: Apache-2.0
//! Host tests and deterministic fuzzing for the packet modules.

use alloc::vec::Vec;
use std::format;
use std::string::ToString;
use std::vec;

use crate::NetError;
use crate::addr::{
    IpAddr, Ipv4Addr, Ipv6Addr, MacAddr, SocketAddr, add_sum, checksum, checksum_verifies,
    finish_sum, pseudo_v4, pseudo_v6,
};
use crate::arp::{self, ArpCache, ArpPacket, CACHE_CAPACITY, OP_REPLY, OP_REQUEST};
use crate::dhcp::{self, DhcpClient, State as DhcpState};
use crate::dns::{self, DnsError, RecordData};
use crate::eth::{ETHERTYPE_ARP, ETHERTYPE_IPV4, ETHERTYPE_IPV6, parse as parse_eth};
use crate::icmp;
use crate::ipv4;
use crate::ipv6;
use crate::udp::{self, UDP_HEADER_LEN};

/// Small deterministic PRNG (xorshift64*) for repeatable fuzzing.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }

    pub(crate) fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub(crate) fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| (self.next() >> 24) as u8).collect()
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn addresses_format_and_parse() {
    let mac: MacAddr = "52:54:00:12:34:56".parse().unwrap();
    assert_eq!(mac.0, [0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
    assert_eq!(format!("{mac}"), "52:54:00:12:34:56");
    assert!("52:54:00:12:34".parse::<MacAddr>().is_err());
    assert!("52:54:00:12:34:5g".parse::<MacAddr>().is_err());
    assert!("52:54:00:12:34:56:78".parse::<MacAddr>().is_err());
    assert_eq!(MacAddr::ZERO, MacAddr::default());
    assert!(MacAddr::BROADCAST.is_broadcast() && MacAddr::BROADCAST.is_multicast());
    assert!(!MacAddr::new([0x02, 0, 0, 0, 0, 1]).is_multicast());

    let v4: Ipv4Addr = "10.0.2.15".parse().unwrap();
    assert_eq!(v4.octets(), [10, 0, 2, 15]);
    assert_eq!(format!("{v4}"), "10.0.2.15");
    assert_eq!(Ipv4Addr::from_u32(v4.to_u32()), v4);
    assert_eq!(v4.to_u32(), 0x0a00_020f);
    for bad in [
        "10.0.2",
        "10.0.2.256",
        "10.0.2.1.5",
        "",
        "1.2.3.",
        "a.b.c.d",
        "1.2.3.4 ",
    ] {
        assert!(bad.parse::<Ipv4Addr>().is_err(), "accepted {bad:?}");
    }
    assert!(Ipv4Addr::UNSPECIFIED.is_unspecified());
    assert!(Ipv4Addr::BROADCAST.is_broadcast());
    assert!(Ipv4Addr::new(224, 0, 0, 1).is_multicast());
    assert!(!Ipv4Addr::new(239, 0, 0, 1).is_unspecified());

    // RFC 5952 canonical text.
    let cases = [
        ("2001:db8::1", [0x2001, 0x0db8, 0, 0, 0, 0, 0, 1]),
        ("::", [0; 8]),
        ("::1", [0, 0, 0, 0, 0, 0, 0, 1]),
        ("2001:db8::1:0:0:1", [0x2001, 0x0db8, 0, 0, 1, 0, 0, 1]),
        ("1:0:0:2::3", [1, 0, 0, 2, 0, 0, 0, 3]),
        ("1:2:3:4:5:6:7:8", [1, 2, 3, 4, 5, 6, 7, 8]),
        ("fe80::1", [0xfe80, 0, 0, 0, 0, 0, 0, 1]),
        ("::ffff:192.0.2.1", [0, 0, 0, 0, 0, 0xffff, 0xc000, 0x0201]),
    ];
    for (text, segs) in cases {
        let a = Ipv6Addr::from_segments(segs);
        assert_eq!(format!("{a}"), text);
        let parsed: Ipv6Addr = text.parse().unwrap();
        assert_eq!(parsed, a);
    }
    assert_eq!(
        "2001:DB8::1".parse::<Ipv6Addr>().unwrap().to_string(),
        "2001:db8::1"
    );
    for bad in [
        "",
        "1::2::3",
        "12345::",
        "1:2:3:4:5:6:7:8:9",
        "1:2:3:4:5:6:7",
        "1:::2",
        "g::1",
        "::1.2.3",
        "1:2:3:4:5:6:7:8::",
        "1::2:3:4:5:6:7:8",
    ] {
        assert!(bad.parse::<Ipv6Addr>().is_err(), "accepted {bad:?}");
    }
    assert_eq!(Ipv6Addr::LOOPBACK.to_string(), "::1");
    assert!(Ipv6Addr::UNSPECIFIED.is_unspecified());
    let ll = Ipv6Addr::new([0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert!(ll.is_unicast_link_local() && !ll.is_unique_local() && !ll.is_multicast());
    let ula = Ipv6Addr::new([0xfc, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert!(ula.is_unique_local() && !ula.is_unicast_link_local());
    let mc = Ipv6Addr::new([0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert!(mc.is_multicast());
    assert!(!ll.is_multicast());

    assert_eq!(IpAddr::V4(v4).version(), 4);
    assert_eq!(IpAddr::V6(Ipv6Addr::LOOPBACK).version(), 6);
    assert_eq!(IpAddr::V4(v4).as_v4(), Some(v4));
    assert_eq!(IpAddr::V6(Ipv6Addr::LOOPBACK).as_v4(), None);
    assert_eq!(
        IpAddr::V6(Ipv6Addr::LOOPBACK).as_v6(),
        Some(Ipv6Addr::LOOPBACK)
    );
    assert!(IpAddr::V4(Ipv4Addr::UNSPECIFIED).is_unspecified());
    assert_eq!(format!("{}", IpAddr::V6(Ipv6Addr::LOOPBACK)), "::1");
    let sa = SocketAddr::v4(v4, 80);
    assert_eq!(format!("{sa}"), "10.0.2.15:80");
    assert_eq!(sa.port(), 80);
    let sa6 = SocketAddr::v6(Ipv6Addr::LOOPBACK, 443);
    assert_eq!(format!("{sa6}"), "[::1]:443");
}

#[test]
fn checksums_match_rfc1071_and_pseudo_headers() {
    // Classic IPv4 header from RFC 1071 / Stevens: checksum 0xb861.
    let header: [u8; 20] = [
        0x45, 0x00, 0x00, 0x73, 0x00, 0x00, 0x40, 0x00, 0x40, 0x11, 0x00, 0x00, 0xc0, 0xa8, 0x00,
        0x01, 0xc0, 0xa8, 0x00, 0xc7,
    ];
    assert_eq!(checksum(&header), 0xb861);
    let mut with_sum = header;
    with_sum[10..12].copy_from_slice(&0xb861u16.to_be_bytes());
    assert!(checksum_verifies(&with_sum));
    with_sum[11] ^= 1;
    assert!(!checksum_verifies(&with_sum));

    // Odd-length data pads the last byte in the low half of the word.
    assert_eq!(
        checksum(&[0x01, 0x02, 0x03]),
        !((0x0102u32 + 0x0300) as u16)
    );
    let mut sum = add_sum(0, &[0x01, 0x02]);
    sum = add_sum(sum, &[0x03]);
    assert_eq!(finish_sum(sum), checksum(&[0x01, 0x02, 0x03]));
    assert_eq!(checksum(&[]), 0xffff);
    assert_eq!(checksum(&[0xff, 0xff]), 0);

    let src4 = Ipv4Addr::new(10, 0, 2, 15);
    let dst4 = Ipv4Addr::new(10, 0, 2, 2);
    let seg = [0x12, 0x34, 0x00, 0x35, 0x00, 0x0c, 0x00, 0x00, 1, 2, 3, 4];
    let s4 = pseudo_v4(src4, dst4, 17, &seg);
    let mut check = seg;
    check[6..8].copy_from_slice(&s4.to_be_bytes());
    assert_eq!(pseudo_v4(src4, dst4, 17, &check), 0);
    // A different protocol or length changes the sum.
    assert_ne!(pseudo_v4(src4, dst4, 6, &seg), s4);
    let mut short = seg.to_vec();
    short.pop();
    assert_ne!(pseudo_v4(src4, dst4, 17, &short), s4);

    let src6 = "2001:db8::1".parse::<Ipv6Addr>().unwrap();
    let dst6 = "2001:db8::2".parse::<Ipv6Addr>().unwrap();
    let s6 = pseudo_v6(src6, dst6, 17, &seg);
    let mut check6 = seg;
    check6[6..8].copy_from_slice(&s6.to_be_bytes());
    assert_eq!(pseudo_v6(src6, dst6, 17, &check6), 0);
    // The IPv6 pseudo-header length is 32 bits and part of the sum.
    assert_ne!(
        pseudo_v6(Ipv6Addr::UNSPECIFIED, Ipv6Addr::UNSPECIFIED, 0, &[0; 4]),
        0
    );
}

#[test]
fn ethernet_parse_and_build() {
    let dst = MacAddr::BROADCAST;
    let src = MacAddr::new([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
    let mut frame = Vec::new();
    crate::eth::build(&mut frame, dst, src, ETHERTYPE_ARP, &[1, 2, 3, 4]);
    assert_eq!(frame.len(), 18);
    let p = parse_eth(&frame).unwrap();
    assert_eq!(p.dst, dst);
    assert_eq!(p.src, src);
    assert_eq!(p.ethertype, ETHERTYPE_ARP);
    assert_eq!(p.payload, &[1, 2, 3, 4]);
    assert_eq!(ETHERTYPE_IPV4, 0x0800);
    assert_eq!(ETHERTYPE_IPV6, 0x86dd);
    assert_eq!(parse_eth(&frame[..13]).unwrap_err(), NetError::Short);
    // Padding after the payload stays in the slice; upper layers trim.
    frame.extend_from_slice(&[0; 46]);
    assert_eq!(parse_eth(&frame).unwrap().payload.len(), 50);
}

#[test]
fn arp_roundtrip_validation_and_cache() {
    let mac = MacAddr::new([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
    let ip = Ipv4Addr::new(10, 0, 2, 15);
    let gw = Ipv4Addr::new(10, 0, 2, 2);
    let mut out = Vec::new();
    arp::request(&mut out, mac, ip, gw);
    assert_eq!(out.len(), arp::ARP_LEN);
    let p = arp::parse(&out).unwrap();
    assert_eq!(
        p,
        ArpPacket {
            operation: OP_REQUEST,
            sender_mac: mac,
            sender_ip: ip,
            target_mac: MacAddr::ZERO,
            target_ip: gw
        }
    );
    let mut out2 = Vec::new();
    arp::reply(&mut out2, mac, ip, MacAddr::BROADCAST, gw);
    let p2 = arp::parse(&out2).unwrap();
    assert_eq!(p2.operation, OP_REPLY);
    assert_eq!(p2.sender_mac, mac);
    assert_eq!(p2.target_mac, MacAddr::BROADCAST);
    assert_eq!(p2.target_ip, gw);

    assert_eq!(arp::parse(&out[..27]).unwrap_err(), NetError::Short);
    for (off, val) in [(0usize, 2u8), (2, 0x86), (4, 7), (5, 16), (7, 3)] {
        let mut bad = out.clone();
        bad[off] = val;
        assert_eq!(
            arp::parse(&bad).unwrap_err(),
            NetError::BadField,
            "offset {off}"
        );
    }
    let mut padded = out.clone();
    padded.extend_from_slice(&[0; 18]);
    assert!(arp::parse(&padded).is_ok());

    let mut cache = ArpCache::new(1000);
    assert!(cache.is_empty(0));
    assert_eq!(cache.lookup(ip, 0), None);
    assert_eq!(cache.misses, 1);
    cache.insert(gw, mac, 0);
    assert_eq!(cache.lookup(gw, 999), Some(mac));
    assert_eq!(cache.hits, 1);
    assert_eq!(
        cache.lookup(gw, 1000),
        None,
        "entry expires at now == expiry"
    );
    // The expired entry was dropped and is not counted as live.
    assert_eq!(cache.len(0), 0);
    cache.insert(gw, mac, 1000);
    assert_eq!(cache.len(1999), 1);
    assert_eq!(cache.len(2000), 0);
}

#[test]
fn arp_cache_eviction_and_refresh() {
    let mac = |i: u8| MacAddr::new([0x02, 0, 0, 0, 0, i]);
    let mut cache = ArpCache::new(100);
    for i in 1..=CACHE_CAPACITY as u8 {
        cache.insert(Ipv4Addr::new(10, 0, 0, i), mac(i), u64::from(i));
    }
    // Entry i expires at 100 + i.
    assert_eq!(cache.len(100), CACHE_CAPACITY);
    assert_eq!(cache.len(101), CACHE_CAPACITY - 1);
    // Refreshing entry 1 at t=500 makes it expire at 600.
    cache.insert(Ipv4Addr::new(10, 0, 0, 1), mac(99), 500);
    assert_eq!(cache.lookup(Ipv4Addr::new(10, 0, 0, 1), 590), Some(mac(99)));
    // At t=550 the other entries are expired, so the new mapping reuses their
    // slot instead of evicting the live entry 1.
    cache.insert(Ipv4Addr::new(10, 0, 0, 200), mac(200), 550);
    assert_eq!(cache.lookup(Ipv4Addr::new(10, 0, 0, 2), 560), None);
    assert_eq!(cache.lookup(Ipv4Addr::new(10, 0, 0, 1), 560), Some(mac(99)));
    assert_eq!(
        cache.lookup(Ipv4Addr::new(10, 0, 0, 200), 560),
        Some(mac(200))
    );
    // Everything expires; new entries replace expired slots.
    cache.insert(Ipv4Addr::new(10, 0, 0, 201), mac(201), 10_000);
    assert_eq!(cache.len(10_000), 1);
    cache.insert(Ipv4Addr::new(10, 0, 0, 202), mac(202), 10_000);
    assert_eq!(cache.len(10_000), 2);
    assert_eq!(cache.lookup(Ipv4Addr::new(10, 0, 0, 1), 10_000), None);
    // A full cache of live entries evicts the one that expires first.
    let mut live = ArpCache::new(10_000);
    for i in 1..=CACHE_CAPACITY as u8 {
        live.insert(Ipv4Addr::new(10, 0, 0, i), mac(i), u64::from(i));
    }
    live.insert(Ipv4Addr::new(10, 0, 0, 250), mac(250), 100);
    assert_eq!(
        live.lookup(Ipv4Addr::new(10, 0, 0, 1), 100),
        None,
        "oldest evicted"
    );
    assert_eq!(live.lookup(Ipv4Addr::new(10, 0, 0, 2), 100), Some(mac(2)));
    assert_eq!(
        live.lookup(Ipv4Addr::new(10, 0, 0, 250), 100),
        Some(mac(250))
    );
    live.clear();
    assert!(live.is_empty(0));
}

#[test]
fn ipv4_roundtrip_and_validation() {
    let src = Ipv4Addr::new(10, 0, 2, 15);
    let dst = Ipv4Addr::new(10, 0, 2, 2);
    let payload = b"hello";
    let mut out = Vec::new();
    ipv4::build(&mut out, src, dst, ipv4::PROTO_UDP, 64, 0x1234, payload).unwrap();
    assert_eq!(out.len(), 20 + payload.len());
    assert_eq!(out[0], 0x45);
    assert_eq!(out[6] & 0x3f, 0);
    let p = ipv4::parse(&out).unwrap();
    assert_eq!(p.src, src);
    assert_eq!(p.dst, dst);
    assert_eq!(p.protocol, ipv4::PROTO_UDP);
    assert_eq!(p.ttl, 64);
    assert_eq!(p.identification, 0x1234);
    assert_eq!(p.total_len, 25);
    assert_eq!(p.header_len, 20);
    assert_eq!(p.payload, payload);

    // Trailing Ethernet padding is ignored through total length.
    let mut padded = out.clone();
    padded.extend_from_slice(&[0xff; 18]);
    assert_eq!(ipv4::parse(&padded).unwrap().payload, payload);

    // Options: IHL = 6 (24-byte header) with four NOP bytes.
    let mut opts = out.clone();
    opts[0] = 0x46;
    opts.splice(20..20, [1, 1, 1, 1]);
    opts[2..4].copy_from_slice(&29u16.to_be_bytes());
    opts[10..12].copy_from_slice(&[0, 0]);
    let sum = checksum(&opts[..24]);
    opts[10..12].copy_from_slice(&sum.to_be_bytes());
    let p = ipv4::parse(&opts).unwrap();
    assert_eq!(p.header_len, 24);
    assert_eq!(p.payload, payload);

    assert_eq!(ipv4::parse(&out[..19]).unwrap_err(), NetError::Short);
    let mut bad = out.clone();
    bad[0] = 0x55;
    assert_eq!(ipv4::parse(&bad).unwrap_err(), NetError::BadVersion);
    let mut bad = out.clone();
    bad[0] = 0x44;
    assert_eq!(ipv4::parse(&bad).unwrap_err(), NetError::BadHeader);
    let mut bad = out.clone();
    bad[11] ^= 1;
    assert_eq!(ipv4::parse(&bad).unwrap_err(), NetError::BadChecksum);
    let mut bad = out.clone();
    bad[2..4].copy_from_slice(&100u16.to_be_bytes());
    assert_eq!(ipv4::parse(&bad).unwrap_err(), NetError::BadLength);
    let mut bad = out.clone();
    bad[2..4].copy_from_slice(&19u16.to_be_bytes());
    assert_eq!(ipv4::parse(&bad).unwrap_err(), NetError::BadLength);
    // MF flag and fragment offset are rejected as fragments.
    for frag in [0x2000u16, 0x0001, 0x4001] {
        let mut bad = out.clone();
        bad[6..8].copy_from_slice(&frag.to_be_bytes());
        bad[10..12].copy_from_slice(&[0, 0]);
        let sum = checksum(&bad[..20]);
        bad[10..12].copy_from_slice(&sum.to_be_bytes());
        assert_eq!(ipv4::parse(&bad).unwrap_err(), NetError::Fragmented);
    }
    // DF (0x4000) alone is allowed.
    let mut df = out.clone();
    df[6..8].copy_from_slice(&0x4000u16.to_be_bytes());
    df[10..12].copy_from_slice(&[0, 0]);
    let sum = checksum(&df[..20]);
    df[10..12].copy_from_slice(&sum.to_be_bytes());
    assert!(ipv4::parse(&df).is_ok());

    let mut too_big = Vec::new();
    assert_eq!(
        ipv4::build(&mut too_big, src, dst, 17, 64, 0, &[0; 65_516]).unwrap_err(),
        NetError::TooLong
    );
    assert!(
        too_big.is_empty(),
        "failed build must not leave bytes behind"
    );
    // Broadcast helper.
    let mask = Ipv4Addr::new(255, 255, 255, 0);
    assert!(ipv4::is_broadcast_for(
        Ipv4Addr::new(10, 0, 2, 15),
        mask,
        Ipv4Addr::BROADCAST
    ));
    assert!(ipv4::is_broadcast_for(
        Ipv4Addr::new(10, 0, 2, 15),
        mask,
        Ipv4Addr::new(10, 0, 2, 255)
    ));
    assert!(!ipv4::is_broadcast_for(
        Ipv4Addr::new(10, 0, 2, 15),
        mask,
        Ipv4Addr::new(10, 0, 3, 255)
    ));
    assert!(!ipv4::is_broadcast_for(
        Ipv4Addr::new(10, 0, 2, 15),
        mask,
        Ipv4Addr::new(10, 0, 2, 0)
    ));
    assert!(!ipv4::is_broadcast_for(
        Ipv4Addr::new(10, 0, 2, 15),
        Ipv4Addr::new(255, 255, 255, 255),
        Ipv4Addr::new(10, 0, 2, 255)
    ));
}

#[test]
fn ipv6_roundtrip_extensions_and_validation() {
    let src = "2001:db8::1".parse::<Ipv6Addr>().unwrap();
    let dst = "2001:db8::2".parse::<Ipv6Addr>().unwrap();
    let payload = [0xaa, 0xbb, 0xcc];
    let mut out = Vec::new();
    ipv6::build(&mut out, src, dst, ipv6::NH_UDP, 64, &payload).unwrap();
    assert_eq!(out.len(), 40 + 3);
    let p = ipv6::parse(&out).unwrap();
    assert_eq!(p.src, src);
    assert_eq!(p.dst, dst);
    assert_eq!(p.hop_limit, 64);
    assert_eq!(p.next_header, ipv6::NH_UDP);
    assert_eq!(p.first_next_header, ipv6::NH_UDP);
    assert_eq!(p.traffic_class, 0);
    assert_eq!(p.flow_label, 0);
    assert_eq!(p.payload, &payload);

    // Hop-by-hop (len 0 = 8 bytes) followed by destination options (len 1 =
    // 16 bytes), then three payload bytes.
    let mut ext = out[..40].to_vec();
    ext[6] = ipv6::NH_HOP_BY_HOP;
    ext[4..6].copy_from_slice(&(8u16 + 16 + 3).to_be_bytes());
    ext.extend_from_slice(&[ipv6::NH_DEST_OPTS, 0, 0, 0, 0, 0, 0, 0]);
    ext.extend_from_slice(&[ipv6::NH_UDP, 1]);
    ext.extend_from_slice(&[0; 14]);
    ext.extend_from_slice(&payload);
    let p = ipv6::parse(&ext).unwrap();
    assert_eq!(p.first_next_header, ipv6::NH_HOP_BY_HOP);
    assert_eq!(p.next_header, ipv6::NH_UDP);
    assert_eq!(p.payload, &payload);

    // Fragment header is rejected.
    let mut frag = out[..40].to_vec();
    frag[4..6].copy_from_slice(&8u16.to_be_bytes());
    frag[6] = ipv6::NH_FRAGMENT;
    frag.extend_from_slice(&[ipv6::NH_UDP, 0, 0, 1, 0, 0, 0, 0]);
    assert_eq!(ipv6::parse(&frag).unwrap_err(), NetError::Fragmented);

    // Authentication header skips by its declared length.
    let mut ah = out[..40].to_vec();
    ah[4..6].copy_from_slice(&(12u16 + 2).to_be_bytes());
    ah[6] = ipv6::NH_AUTH;
    ah.extend_from_slice(&[ipv6::NH_UDP, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    ah.extend_from_slice(&[9, 9]);
    let p = ipv6::parse(&ah).unwrap();
    assert_eq!(p.next_header, ipv6::NH_UDP);
    assert_eq!(p.payload, &[9, 9]);

    // Too many chained extension headers.
    let mut chain = out[..40].to_vec();
    chain[6] = ipv6::NH_DEST_OPTS;
    for _ in 0..=ipv6::MAX_EXTENSIONS {
        chain.extend_from_slice(&[ipv6::NH_DEST_OPTS, 0, 0, 0, 0, 0, 0, 0]);
    }
    chain.extend_from_slice(&[ipv6::NH_UDP, 0, 0, 0, 0, 0, 0, 0]);
    let n = (chain.len() - 40) as u16;
    chain[4..6].copy_from_slice(&n.to_be_bytes());
    assert_eq!(ipv6::parse(&chain).unwrap_err(), NetError::BadHeader);

    // Bad extension length and truncated payload.
    let mut bad = out[..40].to_vec();
    bad[4..6].copy_from_slice(&8u16.to_be_bytes());
    bad[6] = ipv6::NH_DEST_OPTS;
    bad.extend_from_slice(&[ipv6::NH_UDP, 9, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ipv6::parse(&bad).unwrap_err(), NetError::BadHeader);
    let mut bad = out[..40].to_vec();
    bad[4..6].copy_from_slice(&100u16.to_be_bytes());
    assert_eq!(ipv6::parse(&bad).unwrap_err(), NetError::BadLength);
    assert_eq!(ipv6::parse(&out[..39]).unwrap_err(), NetError::Short);
    let mut bad = out.clone();
    bad[0] = 0x40;
    assert_eq!(ipv6::parse(&bad).unwrap_err(), NetError::BadVersion);
    let mut too_big = Vec::new();
    assert_eq!(
        ipv6::build(&mut too_big, src, dst, 17, 64, &[0; 65_536]).unwrap_err(),
        NetError::TooLong
    );
}

#[test]
fn icmp_echo_both_families() {
    let mut out = Vec::new();
    icmp::build_echo_v4(&mut out, false, 0x1234, 7, b"zelqa");
    let e = icmp::parse_echo_v4(&out).unwrap();
    assert!(!e.reply);
    assert_eq!(e.identifier, 0x1234);
    assert_eq!(e.sequence, 7);
    assert_eq!(e.data, b"zelqa");
    let mut reply = Vec::new();
    icmp::build_echo_v4(&mut reply, true, 0x1234, 7, b"zelqa");
    let e = icmp::parse_echo_v4(&reply).unwrap();
    assert!(e.reply);
    assert_eq!(e.data, b"zelqa");
    let mut bad = reply.clone();
    bad[8] ^= 1;
    assert_eq!(
        icmp::parse_echo_v4(&bad).unwrap_err(),
        NetError::BadChecksum
    );
    let mut bad = reply.clone();
    bad[0] = 3;
    assert_eq!(
        icmp::parse_echo_v4(&bad).unwrap_err(),
        NetError::Unsupported
    );
    let mut bad = reply.clone();
    bad[1] = 1;
    assert_eq!(icmp::parse_echo_v4(&bad).unwrap_err(), NetError::BadField);
    assert_eq!(icmp::parse_echo_v4(&[0; 7]).unwrap_err(), NetError::Short);

    let src = "fe80::1".parse::<Ipv6Addr>().unwrap();
    let dst = "fe80::2".parse::<Ipv6Addr>().unwrap();
    let mut v6 = Vec::new();
    icmp::build_echo_v6(&mut v6, src, dst, false, 9, 1, &[1, 2, 3, 4]);
    let e = icmp::parse_echo_v6(src, dst, &v6).unwrap();
    assert!(!e.reply);
    assert_eq!(e.identifier, 9);
    assert_eq!(e.sequence, 1);
    assert_eq!(e.data, &[1, 2, 3, 4]);
    // The checksum is bound to the pseudo-header addresses.
    let other = "fe80::3".parse::<Ipv6Addr>().unwrap();
    assert_eq!(
        icmp::parse_echo_v6(other, dst, &v6).unwrap_err(),
        NetError::BadChecksum
    );
    assert_eq!(
        icmp::parse_echo_v6(src, dst, &v6[..7]).unwrap_err(),
        NetError::Short
    );
}

#[test]
fn udp_v4_and_v6_roundtrips_and_validation() {
    let s4 = Ipv4Addr::new(10, 0, 2, 15);
    let d4 = Ipv4Addr::new(10, 0, 2, 2);
    let mut out = Vec::new();
    udp::build_v4(&mut out, s4, d4, 68, 67, b"dhcp").unwrap();
    assert_eq!(out.len(), UDP_HEADER_LEN + 4);
    let d = udp::parse_v4(s4, d4, &out).unwrap();
    assert_eq!(d.src_port, 68);
    assert_eq!(d.dst_port, 67);
    assert_eq!(d.payload, b"dhcp");
    // Padded Ethernet frame: bytes after the declared length are ignored.
    let mut padded = out.clone();
    padded.extend_from_slice(&[0xee; 10]);
    let d = udp::parse_v4(s4, d4, &padded).unwrap();
    assert_eq!(d.payload, b"dhcp");
    // Zero checksum is legal in IPv4.
    let mut zero = out.clone();
    zero[6..8].copy_from_slice(&[0, 0]);
    assert!(udp::parse_v4(s4, d4, &zero).is_ok());
    // Wrong checksum, wrong pseudo-header address, bad length, short.
    let mut bad = out.clone();
    bad[7] ^= 1;
    assert_eq!(
        udp::parse_v4(s4, d4, &bad).unwrap_err(),
        NetError::BadChecksum
    );
    let other4 = Ipv4Addr::new(10, 0, 2, 16);
    assert_eq!(
        udp::parse_v4(other4, d4, &out).unwrap_err(),
        NetError::BadChecksum
    );
    let mut bad = out.clone();
    bad[4..6].copy_from_slice(&7u16.to_be_bytes());
    assert_eq!(
        udp::parse_v4(s4, d4, &bad).unwrap_err(),
        NetError::BadLength
    );
    let mut bad = out.clone();
    bad[4..6].copy_from_slice(&20u16.to_be_bytes());
    assert_eq!(
        udp::parse_v4(s4, d4, &bad).unwrap_err(),
        NetError::BadLength
    );
    assert_eq!(
        udp::parse_v4(s4, d4, &out[..7]).unwrap_err(),
        NetError::Short
    );

    let s6 = "2001:db8::1".parse::<Ipv6Addr>().unwrap();
    let d6 = "2001:db8::2".parse::<Ipv6Addr>().unwrap();
    let mut v6 = Vec::new();
    udp::build_v6(&mut v6, s6, d6, 5353, 5353, b"dns!").unwrap();
    let d = udp::parse_v6(s6, d6, &v6).unwrap();
    assert_eq!(d.src_port, 5353);
    assert_eq!(d.dst_port, 5353);
    assert_eq!(d.payload, b"dns!");
    let other6 = "2001:db8::3".parse::<Ipv6Addr>().unwrap();
    assert_eq!(
        udp::parse_v6(other6, d6, &v6).unwrap_err(),
        NetError::BadChecksum
    );
    // Zero checksum is forbidden in IPv6.
    let mut zero = v6.clone();
    zero[6..8].copy_from_slice(&[0, 0]);
    assert_eq!(
        udp::parse_v6(s6, d6, &zero).unwrap_err(),
        NetError::BadChecksum
    );
    // A computed checksum of zero is sent as 0xffff, never zero.
    let mut ffff = Vec::new();
    udp::build_v6(
        &mut ffff,
        Ipv6Addr::UNSPECIFIED,
        Ipv6Addr::UNSPECIFIED,
        1,
        1,
        &[0xff; 8],
    )
    .unwrap();
    assert_ne!(&ffff[6..8], &[0, 0]);
    let mut too_big = Vec::new();
    assert_eq!(
        udp::build_v4(&mut too_big, s4, d4, 1, 2, &[0; 65_508]).unwrap_err(),
        NetError::TooLong
    );
}

#[test]
fn parsers_survive_mutation_and_random_bytes() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let src = Ipv4Addr::new(10, 0, 2, 15);
    let dst = Ipv4Addr::new(10, 0, 2, 2);
    let src6 = "2001:db8::1".parse::<Ipv6Addr>().unwrap();
    let dst6 = "2001:db8::2".parse::<Ipv6Addr>().unwrap();

    let mut v4 = Vec::new();
    ipv4::build(&mut v4, src, dst, ipv4::PROTO_UDP, 64, 1, b"payload").unwrap();
    let mut v6 = Vec::new();
    ipv6::build(&mut v6, src6, dst6, ipv6::NH_UDP, 64, b"payload").unwrap();
    let mut udp4 = Vec::new();
    udp::build_v4(&mut udp4, src, dst, 1, 2, b"data").unwrap();
    let mut udp6 = Vec::new();
    udp::build_v6(&mut udp6, src6, dst6, 1, 2, b"data").unwrap();
    let mut arp_bytes = Vec::new();
    arp::request(&mut arp_bytes, MacAddr::BROADCAST, src, dst);
    let mut icmp4 = Vec::new();
    icmp::build_echo_v4(&mut icmp4, false, 1, 2, b"ping");
    let mut icmp6 = Vec::new();
    icmp::build_echo_v6(&mut icmp6, src6, dst6, false, 1, 2, b"ping");
    let mut eth_bytes = Vec::new();
    crate::eth::build(
        &mut eth_bytes,
        MacAddr::BROADCAST,
        MacAddr::ZERO,
        ETHERTYPE_ARP,
        &arp_bytes,
    );

    let seeds: [&[u8]; 8] = [
        &v4, &v6, &udp4, &udp6, &arp_bytes, &icmp4, &icmp6, &eth_bytes,
    ];
    let mut accepted = 0usize;
    for i in 0..4000usize {
        let seed = seeds[i % seeds.len()];
        let mut buf = seed.to_vec();
        match i % 4 {
            0 => {
                let n = rng.below(buf.len() + 1);
                buf.truncate(n);
            }
            1 => {
                for _ in 0..1 + rng.below(2) {
                    if buf.is_empty() {
                        break;
                    }
                    let at = rng.below(buf.len());
                    buf[at] ^= (rng.next() as u8) | 1;
                }
            }
            2 => {
                let n = rng.below(24);
                let extra = rng.bytes(n);
                buf.extend_from_slice(&extra);
            }
            _ => {
                let n = rng.below(80);
                buf = rng.bytes(n);
            }
        }
        let _ = parse_eth(&buf);
        let _ = arp::parse(&buf);
        if let Ok(p) = ipv4::parse(&buf) {
            accepted += 1;
            let _ = icmp::parse_echo_v4(p.payload);
            let _ = udp::parse_v4(p.src, p.dst, p.payload);
        }
        if let Ok(p) = ipv6::parse(&buf) {
            accepted += 1;
            let _ = icmp::parse_echo_v6(p.src, p.dst, p.payload);
            let _ = udp::parse_v6(p.src, p.dst, p.payload);
        }
        let _ = icmp::parse_echo_v4(&buf);
        let _ = icmp::parse_echo_v6(src6, dst6, &buf);
        let _ = udp::parse_v4(src, dst, &buf);
        let _ = udp::parse_v6(src6, dst6, &buf);
    }
    // Some mutated packets must still parse; this guard fails if a change
    // makes every parser reject everything.
    assert!(accepted > 0, "no mutated packet parsed");
}

#[test]
fn builders_roundtrip_on_random_payloads() {
    let mut rng = Rng(0x1234_5678_9abc_def0);
    for i in 0..300u16 {
        let len = rng.below(120);
        let data = rng.bytes(len);
        let s4 = Ipv4Addr::from_u32(rng.next() as u32);
        let d4 = Ipv4Addr::from_u32(rng.next() as u32);
        let mut b4 = Vec::new();
        ipv4::build(&mut b4, s4, d4, ipv4::PROTO_UDP, (i % 255) as u8, i, &data).unwrap();
        let p = ipv4::parse(&b4).unwrap();
        assert_eq!(p.payload, &data[..]);
        assert_eq!(p.src, s4);
        assert_eq!(p.dst, d4);
        assert_eq!(p.identification, i);

        let mut u4 = Vec::new();
        udp::build_v4(&mut u4, s4, d4, 1000 + i, 2000, &data).unwrap();
        let d = udp::parse_v4(s4, d4, &u4).unwrap();
        assert_eq!(d.payload, &data[..]);
        assert_eq!(d.src_port, 1000 + i);

        let mac = MacAddr::new([0x02, (i >> 8) as u8, i as u8, 1, 2, 3]);
        let mut a = Vec::new();
        arp::request(&mut a, mac, d4, s4);
        assert_eq!(arp::parse(&a).unwrap().sender_mac, mac);

        let mut e = Vec::new();
        icmp::build_echo_v4(&mut e, i % 2 == 0, i, i.wrapping_mul(3), &data);
        let echo = icmp::parse_echo_v4(&e).unwrap();
        assert_eq!(echo.reply, i % 2 == 0);
        assert_eq!(echo.data, &data[..]);

        // IPv4 text roundtrip.
        assert_eq!(format!("{s4}").parse::<Ipv4Addr>().unwrap(), s4);
    }
    // IPv6 roundtrips with random addresses and payloads.
    for _ in 0..200 {
        let mut sb = [0u8; 16];
        let mut db = [0u8; 16];
        sb[..8].copy_from_slice(&rng.next().to_be_bytes());
        db[..8].copy_from_slice(&rng.next().to_be_bytes());
        let s6 = Ipv6Addr(sb);
        let d6 = Ipv6Addr(db);
        let n = rng.below(200);
        let data = rng.bytes(n);
        let mut b6 = Vec::new();
        ipv6::build(&mut b6, s6, d6, ipv6::NH_UDP, 64, &data).unwrap();
        let p = ipv6::parse(&b6).unwrap();
        assert_eq!(p.payload, &data[..]);
        assert_eq!(p.src, s6);
        assert_eq!(p.dst, d6);
        let mut u6 = Vec::new();
        udp::build_v6(&mut u6, s6, d6, 53, 40000, &data).unwrap();
        let d = udp::parse_v6(s6, d6, &u6).unwrap();
        assert_eq!(d.payload, &data[..]);
        let text = format!("{s6}");
        assert_eq!(text.parse::<Ipv6Addr>().unwrap(), s6);
    }
}

/// Builds a DHCP server reply with options as (code, value) pairs.
fn dhcp_reply(xid: u32, yiaddr: [u8; 4], extra: &[(u8, &[u8])]) -> Vec<u8> {
    let mut p = vec![0u8; dhcp::DHCP_HEADER_LEN];
    p[0] = 2; // BOOTREPLY
    p[1] = 1;
    p[2] = 6;
    p[4..8].copy_from_slice(&xid.to_be_bytes());
    p[16..20].copy_from_slice(&yiaddr);
    p.extend_from_slice(&dhcp::MAGIC_COOKIE);
    for (code, value) in extra {
        p.push(*code);
        p.push(value.len() as u8);
        p.extend_from_slice(value);
    }
    p.push(dhcp::OPT_END);
    p
}

#[test]
fn dhcp_exchange_binds_renews_and_handles_nak() {
    let mac = MacAddr::new([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
    let mut c = DhcpClient::new(mac, 0x1234);
    assert_eq!(c.state(), DhcpState::Init);
    let discover = c.start(0);
    assert_eq!(c.state(), DhcpState::Selecting);
    let xid = c.xid();
    // The DISCOVER is a valid BOOTREQUEST with our MAC and no address.
    let m = dhcp::parse(&discover).unwrap();
    assert_eq!(m.op, 1);
    assert_eq!(m.xid, xid);
    assert_eq!(m.chaddr, mac);
    assert_eq!(m.message_type, Some(dhcp::DISCOVER));
    assert!(m.broadcast);
    assert!(m.yiaddr.is_unspecified());

    // Retry after the retry interval repeats the same transaction id; before
    // it, tick is silent.
    assert!(c.tick(500).is_none());
    let retry = c.tick(dhcp::RETRY_MS).expect("DISCOVER retry");
    let rm = dhcp::parse(&retry).unwrap();
    assert_eq!(rm.xid, xid);
    assert_eq!(rm.message_type, Some(dhcp::DISCOVER));
    assert!(c.tick(dhcp::RETRY_MS + dhcp::RETRY_MS * 2 - 1).is_none());

    // Wrong xid is rejected.
    let wrong = dhcp_reply(
        0xdead,
        [10, 0, 2, 15],
        &[(dhcp::OPT_MESSAGE_TYPE, &[dhcp::OFFER])],
    );
    assert_eq!(c.receive(&wrong, 10).unwrap_err(), NetError::BadField);
    let offer = dhcp_reply(
        xid,
        [10, 0, 2, 15],
        &[
            (dhcp::OPT_MESSAGE_TYPE, &[dhcp::OFFER]),
            (dhcp::OPT_SERVER_ID, &[10, 0, 2, 2]),
        ],
    );

    let request = c.receive(&offer, 10).unwrap().expect("REQUEST after OFFER");
    assert_eq!(c.state(), DhcpState::Requesting);
    let req = dhcp::parse(&request).unwrap();
    assert_eq!(req.message_type, Some(dhcp::REQUEST));
    assert_eq!(req.xid, c.xid());
    assert_eq!(req.chaddr, mac);
    assert!(c.tick(500).is_none());
    let retry = c.tick(10 + dhcp::RETRY_MS).expect("REQUEST retry");
    assert_eq!(dhcp::parse(&retry).unwrap().xid, req.xid);

    // ACK: lease accepted with mask, router, DNS and timers.
    let ack = dhcp_reply(
        req.xid,
        [10, 0, 2, 15],
        &[
            (dhcp::OPT_MESSAGE_TYPE, &[dhcp::ACK]),
            (dhcp::OPT_SERVER_ID, &[10, 0, 2, 2]),
            (dhcp::OPT_SUBNET_MASK, &[255, 255, 255, 0]),
            (dhcp::OPT_ROUTER, &[10, 0, 2, 2]),
            (dhcp::OPT_DNS, &[10, 0, 2, 3]),
            (dhcp::OPT_LEASE_TIME, &3600u32.to_be_bytes()),
        ],
    );
    assert!(c.receive(&ack, 20).unwrap().is_none());
    assert_eq!(c.state(), DhcpState::Bound);
    let lease = c.lease().unwrap();
    assert_eq!(lease.ip, Ipv4Addr::new(10, 0, 2, 15));
    assert_eq!(lease.subnet_mask, Ipv4Addr::new(255, 255, 255, 0));
    assert_eq!(lease.router, Some(Ipv4Addr::new(10, 0, 2, 2)));
    assert_eq!(lease.dns, Some(Ipv4Addr::new(10, 0, 2, 3)));
    assert_eq!(lease.server_id, Ipv4Addr::new(10, 0, 2, 2));
    assert_eq!(lease.lease_time_ms, 3_600_000);
    assert_eq!(lease.renew_at_ms, 20 + 1_800_000);
    assert_eq!(lease.rebind_at_ms, 20 + 3_150_000);
    assert_eq!(lease.expires_at_ms, 20 + 3_600_000);
    assert!(!lease.expired(20 + 3_599_999));
    assert!(lease.expired(20 + 3_600_000));

    // No output before T1; at T1 a renewal REQUEST carries ciaddr.
    assert!(c.tick(lease.renew_at_ms - 1).is_none());
    let renew = c.tick(lease.renew_at_ms).expect("renewal REQUEST");
    let rn = dhcp::parse(&renew).unwrap();
    assert_eq!(rn.message_type, Some(dhcp::REQUEST));
    assert_eq!(rn.ciaddr, lease.ip);
    let renew_xid = rn.xid;
    // Retransmit with backoff keeps the xid.
    assert!(c.tick(lease.renew_at_ms + dhcp::RETRY_MS - 1).is_none());
    let again = c.tick(lease.renew_at_ms + dhcp::RETRY_MS).unwrap();
    assert_eq!(dhcp::parse(&again).unwrap().xid, renew_xid);
    // A renewal ACK extends the lease from the ACK time.
    let ack2 = dhcp_reply(
        renew_xid,
        [10, 0, 2, 15],
        &[
            (dhcp::OPT_MESSAGE_TYPE, &[dhcp::ACK]),
            (dhcp::OPT_SERVER_ID, &[10, 0, 2, 2]),
            (dhcp::OPT_SUBNET_MASK, &[255, 255, 255, 0]),
            (dhcp::OPT_LEASE_TIME, &120u32.to_be_bytes()),
            (dhcp::OPT_RENEWAL_TIME, &30u32.to_be_bytes()),
            (dhcp::OPT_REBINDING_TIME, &90u32.to_be_bytes()),
        ],
    );
    let now = lease.renew_at_ms + 5000;
    assert!(c.receive(&ack2, now).unwrap().is_none());
    let lease2 = c.lease().unwrap();
    assert_eq!(lease2.lease_time_ms, 120_000);
    assert_eq!(lease2.renew_at_ms, now + 30_000);
    assert_eq!(lease2.rebind_at_ms, now + 90_000);
    assert_eq!(c.renewal_hints(), (Some(30), Some(90)));
    assert_eq!(c.state(), DhcpState::Bound);

    // At expiry the client starts a fresh DISCOVER.
    let fresh = c.tick(lease2.expires_at_ms).expect("new DISCOVER");
    let fm = dhcp::parse(&fresh).unwrap();
    assert_eq!(fm.message_type, Some(dhcp::DISCOVER));
    assert_eq!(c.state(), DhcpState::Selecting);
    assert!(c.lease().is_none());
}

#[test]
fn dhcp_nak_and_validation() {
    let mac = MacAddr::new([0x02, 0, 0, 0, 0, 1]);
    let mut c = DhcpClient::new(mac, 7);
    c.start(0);
    let offer = dhcp_reply(
        c.xid(),
        [192, 168, 1, 9],
        &[
            (dhcp::OPT_MESSAGE_TYPE, &[dhcp::OFFER]),
            (dhcp::OPT_SERVER_ID, &[192, 168, 1, 1]),
        ],
    );
    // An OFFER without a server id is rejected.
    let no_server = dhcp_reply(
        c.xid(),
        [192, 168, 1, 9],
        &[(dhcp::OPT_MESSAGE_TYPE, &[dhcp::OFFER])],
    );
    assert_eq!(c.receive(&no_server, 1).unwrap_err(), NetError::BadField);
    assert_eq!(c.state(), DhcpState::Selecting);
    let request = c.receive(&offer, 2).unwrap().unwrap();
    let req = dhcp::parse(&request).unwrap();
    assert_eq!(req.message_type, Some(dhcp::REQUEST));
    // An ACK for a different address than requested is rejected.
    let wrong_ip = dhcp_reply(
        req.xid,
        [192, 168, 1, 10],
        &[
            (dhcp::OPT_MESSAGE_TYPE, &[dhcp::ACK]),
            (dhcp::OPT_SUBNET_MASK, &[255, 255, 255, 0]),
        ],
    );
    assert_eq!(c.receive(&wrong_ip, 3).unwrap_err(), NetError::BadField);
    assert_eq!(c.state(), DhcpState::Requesting);
    // NAK sends the client back to Init; the next tick discovers again.
    let nak = dhcp_reply(req.xid, [0; 4], &[(dhcp::OPT_MESSAGE_TYPE, &[dhcp::NAK])]);
    assert!(c.receive(&nak, 4).unwrap().is_none());
    assert_eq!(c.state(), DhcpState::Init);
    assert!(c.lease().is_none());
    let again = c.tick(5).unwrap();
    assert_eq!(
        dhcp::parse(&again).unwrap().message_type,
        Some(dhcp::DISCOVER)
    );
    assert_eq!(c.state(), DhcpState::Selecting);

    // Parser limits and malformed options.
    let mut short = Vec::new();
    assert_eq!(dhcp::parse(&short).unwrap_err(), NetError::Short);
    short.resize(dhcp::DHCP_HEADER_LEN + 3, 0);
    assert_eq!(dhcp::parse(&short).unwrap_err(), NetError::Short);
    let mut bad = offer.clone();
    bad[dhcp::COOKIE_OFFSET] = 0;
    assert_eq!(dhcp::parse(&bad).unwrap_err(), NetError::BadField);
    let mut bad = offer.clone();
    bad[0] = 3;
    assert_eq!(dhcp::parse(&bad).unwrap_err(), NetError::BadField);
    let mut bad = offer.clone();
    bad[2] = 4;
    assert_eq!(dhcp::parse(&bad).unwrap_err(), NetError::BadField);
    // Option length past the end.
    let mut bad = offer.clone();
    let end = bad.len() - 1;
    bad[end] = 6;
    bad.insert(end + 1, 200);
    assert_eq!(dhcp::parse(&bad).unwrap_err(), NetError::Short);
    // Message longer than MAX_MESSAGE.
    let mut huge = offer.clone();
    huge.resize(dhcp::MAX_MESSAGE + 1, 0);
    assert_eq!(dhcp::parse(&huge).unwrap_err(), NetError::TooLong);
    // Wrong message type length.
    let mut bad = offer.clone();
    let pos = dhcp::COOKIE_OFFSET + 4;
    bad[pos + 1] = 2;
    assert_eq!(dhcp::parse(&bad).unwrap_err(), NetError::BadLength);
    // More than 64 options.
    let mut many = vec![0u8; dhcp::DHCP_HEADER_LEN];
    many[0] = 2;
    many[1] = 1;
    many[2] = 6;
    many.extend_from_slice(&dhcp::MAGIC_COOKIE);
    for _ in 0..65 {
        many.extend_from_slice(&[200, 0]);
    }
    many.push(dhcp::OPT_END);
    assert_eq!(dhcp::parse(&many).unwrap_err(), NetError::BadField);
}

#[test]
fn dhcp_fuzz_never_panics() {
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    let seed = {
        let mut c = DhcpClient::new(MacAddr::new([2, 0, 0, 0, 0, 9]), 42);
        c.start(0);
        let x = c.xid();
        dhcp_reply(
            x,
            [10, 0, 2, 15],
            &[
                (dhcp::OPT_MESSAGE_TYPE, &[dhcp::OFFER]),
                (dhcp::OPT_SERVER_ID, &[10, 0, 2, 2]),
                (dhcp::OPT_SUBNET_MASK, &[255, 255, 255, 0]),
                (dhcp::OPT_LEASE_TIME, &3600u32.to_be_bytes()),
            ],
        )
    };
    for i in 0..2000usize {
        let mut buf = seed.clone();
        match i % 3 {
            0 => {
                let at = rng.below(buf.len());
                buf[at] ^= (rng.next() as u8) | 1;
            }
            1 => {
                let n = rng.below(buf.len());
                buf.truncate(n);
            }
            _ => {
                let n = rng.below(40);
                let extra = rng.bytes(n);
                buf.extend_from_slice(&extra);
            }
        }
        let _ = dhcp::parse(&buf);
        // Feed it to a client in every state: must not panic.
        for state_seed in 0..3u64 {
            let mut c = DhcpClient::new(MacAddr::new([2, 0, 0, 0, 0, 9]), 42);
            c.start(0);
            if state_seed >= 1 {
                let x = c.xid();
                let offer = dhcp_reply(
                    x,
                    [10, 0, 2, 15],
                    &[
                        (dhcp::OPT_MESSAGE_TYPE, &[dhcp::OFFER]),
                        (dhcp::OPT_SERVER_ID, &[10, 0, 2, 2]),
                    ],
                );
                let _ = c.receive(&offer, 1);
            }
            if state_seed >= 2 {
                let x = c.xid();
                let ack = dhcp_reply(
                    x,
                    [10, 0, 2, 15],
                    &[
                        (dhcp::OPT_MESSAGE_TYPE, &[dhcp::ACK]),
                        (dhcp::OPT_SUBNET_MASK, &[255, 255, 255, 0]),
                        (dhcp::OPT_LEASE_TIME, &60u32.to_be_bytes()),
                    ],
                );
                let _ = c.receive(&ack, 2);
            }
            let _ = c.receive(&buf, u64::from(i as u32));
            let _ = c.tick(u64::from(i as u32) * 1000);
        }
    }
}

/// Builds a DNS response with the given answers as raw rdata bytes.
fn dns_response(id: u16, flags: u16, answers: &[(u16, u32, &[u8])]) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend_from_slice(&id.to_be_bytes());
    m.extend_from_slice(&flags.to_be_bytes());
    m.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
    // One question: example.com IN A.
    dns::encode_name(&mut m, "example.com").unwrap();
    m.extend_from_slice(&[0, 1, 0, 1]);
    let an = answers.len() as u16;
    m[6..8].copy_from_slice(&an.to_be_bytes());
    for (rtype, ttl, rdata) in answers {
        // Compressed pointer to the question name at offset 12.
        m.extend_from_slice(&[0xc0, 0x0c]);
        m.extend_from_slice(&rtype.to_be_bytes());
        m.extend_from_slice(&[0, 1]);
        m.extend_from_slice(&ttl.to_be_bytes());
        m.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        m.extend_from_slice(rdata);
    }
    m
}

#[test]
fn dns_names_queries_and_responses() {
    let mut wire = Vec::new();
    dns::encode_name(&mut wire, "example.com").unwrap();
    assert_eq!(wire, b"\x07example\x03com\x00".to_vec());
    let (name, end) = dns::decode_name(&wire, 0).unwrap();
    assert_eq!(name, "example.com");
    assert_eq!(end, wire.len());
    // Trailing dot and root.
    let mut wire2 = Vec::new();
    dns::encode_name(&mut wire2, "example.com.").unwrap();
    assert_eq!(wire2, wire);
    let mut root = Vec::new();
    dns::encode_name(&mut root, ".").unwrap();
    assert_eq!(root, vec![0]);
    let (name, end) = dns::decode_name(&root, 0).unwrap();
    assert_eq!(name, "");
    assert_eq!(end, 1);
    // UTF-8 labels pass through unchanged.
    let mut utf = Vec::new();
    dns::encode_name(&mut utf, "blåbær.no").unwrap();
    let (name, _) = dns::decode_name(&utf, 0).unwrap();
    assert_eq!(name, "blåbær.no");
    for bad in ["", "..", "a..b", ".a", "a.", &"a".repeat(64)[..]] {
        if bad == "a." {
            // A single trailing dot on a single label is valid.
            let mut ok = Vec::new();
            assert!(dns::encode_name(&mut ok, bad).is_ok());
            continue;
        }
        assert!(
            dns::encode_name(&mut Vec::new(), bad).is_err(),
            "accepted {bad:?}"
        );
    }
    let long = ["abcdefgh"; 33].join(".");
    assert!(dns::encode_name(&mut Vec::new(), &long).is_err());

    let q = dns::build_query(0x1234, "example.com", dns::TYPE_A).unwrap();
    assert_eq!(&q[..2], &0x1234u16.to_be_bytes());
    assert_eq!(u16::from_be_bytes([q[2], q[3]]), 0x0100);
    assert_eq!(&q[4..6], &[0, 1]);
    assert_eq!(&q[6..12], &[0, 0, 0, 0, 0, 0]);
    assert_eq!(&q[12..], b"\x07example\x03com\x00\x00\x01\x00\x01");

    // A response with an A record behind a compressed name.
    let resp = dns_response(0x1234, 0x8180, &[(dns::TYPE_A, 300, &[93, 184, 216, 34])]);
    let parsed = dns::parse_response(&resp, 0x1234).unwrap();
    assert_eq!(parsed.id, 0x1234);
    assert!(parsed.authoritative || parsed.recursion_available);
    assert!(parsed.recursion_available && !parsed.authoritative);
    assert_eq!(parsed.answers.len(), 1);
    let a = &parsed.answers[0];
    assert_eq!(a.name, "example.com");
    assert_eq!(a.rtype, dns::TYPE_A);
    assert_eq!(a.class, dns::CLASS_IN);
    assert_eq!(a.ttl, 300);
    assert_eq!(a.data, RecordData::A(Ipv4Addr::new(93, 184, 216, 34)));
    assert_eq!(dns::first_a(&parsed), Some(Ipv4Addr::new(93, 184, 216, 34)));
    assert_eq!(dns::first_aaaa(&parsed), None);

    // AAAA and CNAME answers.
    let mut aaaa = [0u8; 16];
    aaaa[0] = 0x20;
    aaaa[1] = 0x01;
    aaaa[15] = 2;
    let mut cname = Vec::new();
    dns::encode_name(&mut cname, "target.example").unwrap();
    let resp = dns_response(
        7,
        0x8580,
        &[(dns::TYPE_CNAME, 60, &cname), (dns::TYPE_AAAA, 60, &aaaa)],
    );
    let parsed = dns::parse_response(&resp, 7).unwrap();
    assert!(parsed.authoritative);
    assert_eq!(parsed.answers.len(), 2);
    assert_eq!(
        parsed.answers[0].data,
        RecordData::Cname(std::string::String::from("target.example"))
    );
    assert_eq!(
        dns::first_aaaa(&parsed),
        Some("2001::2".parse::<Ipv6Addr>().unwrap())
    );
    assert_eq!(dns::first_a(&parsed), None);
    // Unknown record types keep their raw rdata.
    let txt = dns_response(9, 0x8180, &[(16, 10, b"hello")]);
    let parsed = dns::parse_response(&txt, 9).unwrap();
    assert_eq!(parsed.answers[0].data, RecordData::Other(b"hello".to_vec()));

    // Errors.
    assert_eq!(
        dns::parse_response(&resp[..5], 7).unwrap_err(),
        DnsError::Format(NetError::Short)
    );
    assert_eq!(
        dns::parse_response(&resp, 8).unwrap_err(),
        DnsError::WrongId
    );
    let query = dns::build_query(5, "a.no", dns::TYPE_A).unwrap();
    assert_eq!(
        dns::parse_response(&query, 5).unwrap_err(),
        DnsError::NotResponse
    );
    let truncated = dns_response(5, 0x8380, &[(dns::TYPE_A, 60, &[1, 2, 3, 4])]);
    assert_eq!(
        dns::parse_response(&truncated, 5).unwrap_err(),
        DnsError::Truncated
    );
    let nx = dns_response(5, 0x8183, &[]);
    assert_eq!(dns::parse_response(&nx, 5).unwrap_err(), DnsError::Rcode(3));
    // Bad rdata length.
    let mut bad = dns_response(5, 0x8180, &[(dns::TYPE_A, 60, &[1, 2, 3, 4])]);
    let len_at = bad.len() - 6;
    bad[len_at..len_at + 2].copy_from_slice(&100u16.to_be_bytes());
    assert_eq!(
        dns::parse_response(&bad, 5).unwrap_err(),
        DnsError::Format(NetError::Short)
    );
    // Compression pointer loop: name at offset 12 points to itself.
    let mut looped = dns_response(5, 0x8180, &[]);
    looped[12] = 0xc0;
    looped[13] = 0x0c;
    assert_eq!(
        dns::parse_response(&looped, 5).unwrap_err(),
        DnsError::Format(NetError::BadHeader)
    );
    // Pointer out of range.
    let mut oob = dns_response(5, 0x8180, &[]);
    oob[12] = 0xc0;
    oob[13] = 0xff;
    assert_eq!(
        dns::parse_response(&oob, 5).unwrap_err(),
        DnsError::Format(NetError::BadHeader)
    );
    // Reserved label type bits.
    let mut reserved = dns_response(5, 0x8180, &[]);
    reserved[12] = 0x80;
    assert_eq!(
        dns::parse_response(&reserved, 5).unwrap_err(),
        DnsError::Format(NetError::BadHeader)
    );
    // More than MAX_RECORDS answers.
    let mut many = dns_response(5, 0x8180, &[]);
    many[6..8].copy_from_slice(&65u16.to_be_bytes());
    assert_eq!(
        dns::parse_response(&many, 5).unwrap_err(),
        DnsError::Format(NetError::BadLength)
    );
    // decode_name edge cases.
    assert_eq!(dns::decode_name(&[], 0).unwrap_err(), NetError::Short);
    assert_eq!(
        dns::decode_name(&[3, b'a'], 0).unwrap_err(),
        NetError::Short
    );
    assert_eq!(dns::decode_name(&[0], 5).unwrap_err(), NetError::Short);
    assert_eq!(dns::decode_name(&[0xff], 0).unwrap_err(), NetError::Short);
    assert_eq!(
        dns::decode_name(&[0xff, 0], 0).unwrap_err(),
        NetError::BadHeader
    );
    assert_eq!(
        dns::decode_name(&[2, 0xff, 0xfe, 0], 0).unwrap_err(),
        NetError::BadAddress
    );
    // A valid compressed name followed by more bytes reports the right end.
    let mut mixed = vec![0u8; 2];
    dns::encode_name(&mut mixed, "a.no").unwrap();
    let (n, e) = dns::decode_name(&mixed, 2).unwrap();
    assert_eq!(n, "a.no");
    assert_eq!(e, mixed.len());
}

#[test]
fn dns_fuzz_names_and_responses_never_panic() {
    let mut rng = Rng(0x0bad_c0de_1234_5678);
    let valid = dns_response(
        0x4321,
        0x8180,
        &[
            (dns::TYPE_CNAME, 60, b"\x06target\x07example\x00"),
            (dns::TYPE_A, 300, &[10, 0, 2, 2]),
        ],
    );
    let mut accepted = 0usize;
    for i in 0..3000usize {
        let mut buf = valid.clone();
        match i % 4 {
            0 => {
                let at = rng.below(buf.len());
                buf[at] ^= (rng.next() as u8) | 1;
            }
            1 => {
                let n = rng.below(buf.len());
                buf.truncate(n);
            }
            2 => {
                let n = rng.below(20);
                let extra = rng.bytes(n);
                buf.extend_from_slice(&extra);
            }
            _ => {
                let n = rng.below(120);
                buf = rng.bytes(n);
            }
        }
        // Keep the id so the parser reaches the record sections.
        if buf.len() >= 2 && i % 4 != 3 {
            buf[0..2].copy_from_slice(&0x4321u16.to_be_bytes());
        }
        if dns::parse_response(&buf, 0x4321).is_ok() {
            accepted += 1;
        }
        if !buf.is_empty() {
            let at = rng.below(buf.len());
            let _ = dns::decode_name(&buf, at);
        }
    }
    assert!(accepted > 0, "no mutated DNS response parsed");
}

#[test]
fn what_is_far_goes_to_the_router_and_what_is_near_does_not() {
    let own = Ipv4Addr::new(10, 0, 0, 10);
    let mask = Ipv4Addr::new(255, 255, 255, 0);
    let router = Ipv4Addr::new(10, 0, 0, 1);
    let near = Ipv4Addr::new(10, 0, 0, 138);
    let far = Ipv4Addr::new(93, 184, 215, 14);
    let hop = |router, dst| ipv4::next_hop(own, mask, router, dst);
    assert_eq!(hop(Some(router), far), router);
    assert_eq!(hop(Some(router), Ipv4Addr::new(10, 0, 1, 10)), router);
    assert_eq!(hop(Some(router), near), near);
    assert_eq!(hop(Some(router), router), router);
    assert_eq!(hop(None, far), far);
    // A net that everything is in, and one with nothing else in it.
    let all = Ipv4Addr::UNSPECIFIED;
    assert_eq!(ipv4::next_hop(own, all, Some(router), far), far);
    let none = Ipv4Addr::new(255, 255, 255, 255);
    assert_eq!(ipv4::next_hop(own, none, Some(router), near), router);
}

#[test]
fn the_router_and_the_name_server_are_asked_for_in_every_message() {
    let mac = MacAddr([2, 0, 0, 0, 0, 9]);
    let mut client = dhcp::DhcpClient::new(mac, 7);
    let asks = |message: &[u8]| {
        // The options lie after the header and the cookie, each with its length.
        let mut at = 240;
        while message[at] != dhcp::OPT_END {
            let end = at + 2 + usize::from(message[at + 1]);
            if message[at] == dhcp::OPT_WANTED {
                return message[at + 2..end].to_vec();
            }
            at = end;
        }
        Vec::new()
    };
    let wanted = [dhcp::OPT_SUBNET_MASK, dhcp::OPT_ROUTER, dhcp::OPT_DNS];
    let discover = client.start(0);
    let again = client.tick(dhcp::RETRY_MS).expect("asked again");
    for message in [discover, again] {
        let asked = asks(&message);
        assert!(wanted.iter().all(|w| asked.contains(w)), "{asked:?}");
    }
}
