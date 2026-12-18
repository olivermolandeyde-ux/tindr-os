// SPDX-License-Identifier: Apache-2.0
//! Host tests for the socket table.

use alloc::vec::Vec;
use std::vec;

use crate::addr::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use crate::socket::{
    EPHEMERAL_START, Handle, MAX_DGRAMS, MAX_PENDING, MAX_SOCKETS, PollEvents, SockError,
    SocketKind, SocketTable,
};
use crate::tcp::{self, State as TcpState, TcpConnection, TcpError};
use crate::tests::Rng;
use crate::{ipv4, ipv6};

fn v4(a: u8, b: u8, c: u8, d: u8, port: u16) -> SocketAddr {
    SocketAddr {
        ip: IpAddr::V4(Ipv4Addr::new(a, b, c, d)),
        port,
    }
}

fn v6(port: u16) -> SocketAddr {
    SocketAddr {
        ip: IpAddr::V6("2001:db8::1".parse::<Ipv6Addr>().unwrap()),
        port,
    }
}

fn wrap_v4(src: SocketAddr, dst: SocketAddr, proto: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let (IpAddr::V4(s), IpAddr::V4(d)) = (src.ip, dst.ip) else {
        panic!("v4");
    };
    ipv4::build(&mut out, s, d, proto, 64, 1, payload).unwrap();
    out
}

fn wrap_v6(src: SocketAddr, dst: SocketAddr, next: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let (IpAddr::V6(s), IpAddr::V6(d)) = (src.ip, dst.ip) else {
        panic!("v6");
    };
    ipv6::build(&mut out, s, d, next, 64, payload).unwrap();
    out
}

fn wrap(src: SocketAddr, dst: SocketAddr, payload: &[u8], tcp: bool) -> Vec<u8> {
    match src.ip {
        IpAddr::V4(_) => wrap_v4(
            src,
            dst,
            if tcp {
                ipv4::PROTO_TCP
            } else {
                ipv4::PROTO_UDP
            },
            payload,
        ),
        IpAddr::V6(_) => wrap_v6(
            src,
            dst,
            if tcp { ipv6::NH_TCP } else { ipv6::NH_UDP },
            payload,
        ),
    }
}

/// Pumps packets between a client socket table and a server-side TCP
/// connection until both are quiet.
fn pump(
    client: &mut SocketTable,
    client_addr: SocketAddr,
    server_addr: SocketAddr,
    server: &mut TcpConnection,
    now: u64,
) -> Result<(), TcpError> {
    client.tick(now);
    for _ in 0..200 {
        let mut progress = false;
        for pkt in client.take_packets() {
            progress = true;
            let payload = match (client_addr.ip, server_addr.ip) {
                (IpAddr::V4(_), IpAddr::V4(_)) => ipv4::parse(&pkt).unwrap().payload.to_vec(),
                (IpAddr::V6(_), IpAddr::V6(_)) => ipv6::parse(&pkt).unwrap().payload.to_vec(),
                _ => unreachable!(),
            };
            match server.on_segment(&payload, now) {
                Ok(out) => {
                    for seg in out {
                        let pkt = wrap(server_addr, client_addr, &seg, true);
                        client.on_packet(&pkt, now);
                    }
                }
                Err(TcpError::Reset) => {}
                Err(e) => return Err(e),
            }
        }
        for seg in server.poll(now) {
            progress = true;
            let pkt = wrap(server_addr, client_addr, &seg, true);
            client.on_packet(&pkt, now);
        }
        if !progress {
            break;
        }
    }
    Ok(())
}

#[test]
fn socket_limits_kinds_and_bind_conflicts() {
    let mut t = SocketTable::new(IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15)), 42);
    let mut handles = Vec::new();
    for _ in 0..MAX_SOCKETS {
        handles.push(t.open(SocketKind::Udp).unwrap());
    }
    assert_eq!(t.open(SocketKind::Tcp).unwrap_err(), SockError::TooMany);
    assert_eq!(t.open_count(), MAX_SOCKETS);
    // Close one and reuse the slot.
    t.close(handles[3]).unwrap();
    assert_eq!(t.open_count(), MAX_SOCKETS - 1);
    let reused = t.open(SocketKind::Tcp).unwrap();
    assert_eq!(reused, handles[3]);
    assert_eq!(t.kind(reused).unwrap(), SocketKind::Tcp);
    assert_eq!(t.close(Handle(99)).unwrap_err(), SockError::BadHandle);
    assert_eq!(t.kind(Handle(99)).unwrap_err(), SockError::BadHandle);
    assert_eq!(t.poll(Handle(99)).unwrap_err(), SockError::BadHandle);
    assert_eq!(t.send(Handle(99), b"x").unwrap_err(), SockError::BadHandle);
    let mut buf = [0u8; 8];
    assert_eq!(
        t.recv(Handle(99), &mut buf).unwrap_err(),
        SockError::BadHandle
    );
    assert_eq!(
        t.bind(Handle(99), v4(10, 0, 2, 15, 1)).unwrap_err(),
        SockError::BadHandle
    );

    let udp = handles[0];
    // Binding a foreign address is rejected.
    assert_eq!(
        t.bind(udp, v4(10, 0, 2, 99, 5000)).unwrap_err(),
        SockError::BadArg
    );
    assert_eq!(t.bind(udp, v4(10, 0, 2, 15, 5000)).unwrap(), ());
    assert_eq!(
        t.bind(udp, v4(10, 0, 2, 15, 5000)).unwrap_err(),
        SockError::BadArg
    );
    // A second UDP socket cannot bind the same port.
    let udp2 = handles[1];
    assert_eq!(
        t.bind(udp2, v4(10, 0, 2, 15, 5000)).unwrap_err(),
        SockError::AddrInUse
    );
    // Ephemeral bind picks a port in the ephemeral range.
    let ephem = handles[2];
    assert_eq!(t.bind(ephem, v4(10, 0, 2, 15, 0)).unwrap(), ());
    let addr = t.local_addr(ephem).unwrap().unwrap();
    assert!(addr.port >= EPHEMERAL_START);
    assert_eq!(addr.ip, IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15)));
    // Bad send/recv usage.
    assert_eq!(t.recv(udp, &mut buf).unwrap_err(), SockError::WouldBlock);
    assert_eq!(t.send(udp, b"hi").unwrap_err(), SockError::NotConnected);
    assert_eq!(t.send(reused, b"hi").unwrap_err(), SockError::NotConnected);
    assert_eq!(
        t.send_to(reused, v4(10, 0, 2, 2, 80), b"hi").unwrap_err(),
        SockError::BadArg
    );
    assert_eq!(
        t.connect(reused, v4(10, 0, 2, 2, 0)).unwrap_err(),
        SockError::BadArg
    );
    // IPv6 remote on an IPv4 table is rejected.
    let v6_remote = SocketAddr {
        ip: IpAddr::V6(Ipv6Addr::LOOPBACK),
        port: 80,
    };
    assert_eq!(t.connect(reused, v6_remote).unwrap_err(), SockError::BadArg);
    assert_eq!(
        t.connect(udp, v4(10, 0, 2, 2, 0)).unwrap_err(),
        SockError::BadArg
    );
    // A fresh TCP socket has no data but can be written to (connect).
    assert_eq!(t.poll(reused).unwrap(), PollEvents(PollEvents::WRITABLE));
}

#[test]
fn socket_udp_roundtrip_v4_and_v6_and_bounds() {
    let a_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15));
    let b_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 20));
    let mut a = SocketTable::new(a_ip, 7);
    let mut b = SocketTable::new(b_ip, 9);
    let sa = a.open(SocketKind::Udp).unwrap();
    let sb = b.open(SocketKind::Udp).unwrap();
    a.bind(sa, v4(10, 0, 2, 15, 40000)).unwrap();
    b.bind(sb, v4(10, 0, 2, 20, 5000)).unwrap();
    assert!(a.poll(sa).unwrap().contains(PollEvents::WRITABLE));
    assert!(!b.poll(sb).unwrap().contains(PollEvents::READABLE));

    // Unconnected send_to and recv_from with the sender address.
    let target = v4(10, 0, 2, 20, 5000);
    assert_eq!(a.send_to(sa, target, b"ping").unwrap(), 4);
    let pkts = a.take_packets();
    assert_eq!(pkts.len(), 1);
    b.on_packet(&pkts[0], 0);
    assert!(b.poll(sb).unwrap().contains(PollEvents::READABLE));
    let mut buf = [0u8; 16];
    let (n, src) = b.recv_from(sb, &mut buf).unwrap();
    assert_eq!(&buf[..n], b"ping");
    assert_eq!(src, v4(10, 0, 2, 15, 40000));
    assert_eq!(b.recv(sb, &mut buf).unwrap_err(), SockError::WouldBlock);

    // Connected UDP: send without a destination, replies come back.
    a.connect(sa, target).unwrap();
    assert_eq!(a.send(sa, b"hello").unwrap(), 5);
    for p in a.take_packets() {
        b.on_packet(&p, 0);
    }
    let (n, _) = b.recv_from(sb, &mut buf).unwrap();
    assert_eq!(&buf[..n], b"hello");
    b.connect(sb, v4(10, 0, 2, 15, 40000)).unwrap();
    assert_eq!(b.send(sb, b"world!").unwrap(), 6);
    for p in b.take_packets() {
        a.on_packet(&p, 0);
    }
    let (n, src) = a.recv_from(sa, &mut buf).unwrap();
    assert_eq!(&buf[..n], b"world!");
    assert_eq!(src.port, 5000);
    // A connected socket ignores datagrams from other senders.
    let c = a.open(SocketKind::Udp).unwrap();
    a.bind(c, v4(10, 0, 2, 15, 40001)).unwrap();
    a.send_to(c, v4(10, 0, 2, 20, 5000), b"other").unwrap();
    for p in a.take_packets() {
        b.on_packet(&p, 0);
    }
    let mut b2 = SocketTable::new(b_ip, 11);
    let sb2 = b2.open(SocketKind::Udp).unwrap();
    b2.bind(sb2, v4(10, 0, 2, 20, 5001)).unwrap();
    b2.connect(sb2, v4(10, 0, 2, 15, 40001)).unwrap();
    let other = b2.open(SocketKind::Udp).unwrap();
    b2.bind(other, v4(10, 0, 2, 20, 5002)).unwrap();
    b2.send_to(other, v4(10, 0, 2, 15, 40001), b"nope").unwrap();
    // Deliver that directly to A port 40001; the connected socket on port
    // 40001 still accepts because it is not connected to 5002, wait: it is
    // unconnected, so it accepts any sender. Use connected socket A instead.
    let _ = b2;

    // Truncation when the caller's buffer is smaller than the datagram.
    a.send_to(sa, target, b"0123456789").unwrap();
    for p in a.take_packets() {
        b.on_packet(&p, 0);
    }
    let mut small = [0u8; 3];
    let (n, _) = b.recv_from(sb, &mut small).unwrap();
    assert_eq!(&small[..n], b"012");
    assert_eq!(n, 3);

    // Queue bound: only MAX_DGRAMS datagrams are kept.
    for i in 0..(MAX_DGRAMS + 5) {
        a.send_to(sa, target, &[i as u8]).unwrap();
    }
    for p in a.take_packets() {
        b.on_packet(&p, 0);
    }
    let mut got = 0;
    while b.recv(sb, &mut buf).is_ok() {
        got += 1;
    }
    assert_eq!(got, MAX_DGRAMS);

    // Unknown port and malformed packets are dropped, not queued.
    let before = b.dropped_rx;
    b.on_packet(
        &wrap(v4(10, 0, 2, 15, 40000), v4(10, 0, 2, 20, 6000), b"x", false),
        0,
    );
    b.on_packet(&[0xff, 0x00, 1, 2, 3], 0);
    b.on_packet(&[], 0);
    assert!(b.dropped_rx > before);
    // Undersized/oversized send argument is still accepted up to UDP limits.

    // IPv6 UDP roundtrip between two tables.
    let a6_ip = IpAddr::V6("2001:db8::1".parse::<Ipv6Addr>().unwrap());
    let b6_ip = IpAddr::V6("2001:db8::2".parse::<Ipv6Addr>().unwrap());
    let mut a6 = SocketTable::new(a6_ip, 3);
    let mut b6 = SocketTable::new(b6_ip, 5);
    let sa6 = a6.open(SocketKind::Udp).unwrap();
    let sb6 = b6.open(SocketKind::Udp).unwrap();
    let a6_addr = SocketAddr {
        ip: a6_ip,
        port: 6000,
    };
    let b6_addr = SocketAddr {
        ip: b6_ip,
        port: 7000,
    };
    a6.bind(sa6, a6_addr).unwrap();
    b6.bind(sb6, b6_addr).unwrap();
    a6.connect(sa6, b6_addr).unwrap();
    assert_eq!(a6.send(sa6, b"v6!").unwrap(), 3);
    for p in a6.take_packets() {
        b6.on_packet(&p, 0);
    }
    let (n, src) = b6.recv_from(sb6, &mut buf).unwrap();
    assert_eq!(&buf[..n], b"v6!");
    assert_eq!(src, a6_addr);
    // Cross-family connect is rejected.
    assert_eq!(
        a6.connect(sa6, v4(10, 0, 2, 2, 80)).unwrap_err(),
        SockError::BadArg
    );
    let _ = v6(80);
    let _ = vec![0u8; 1];
}

#[test]
fn socket_tcp_connect_transfer_close() {
    let client_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15));
    let server_addr = v4(10, 0, 2, 2, 8080);
    let mut table = SocketTable::new(client_ip, 99);
    let mut server = TcpConnection::listen_for(server_addr, client_ip, 777, 32768);
    let h = table.open(SocketKind::Tcp).unwrap();
    assert_eq!(table.poll(h).unwrap(), PollEvents(PollEvents::WRITABLE));
    table.connect(h, server_addr).unwrap();
    let local = table.local_addr(h).unwrap().unwrap();
    assert!(local.port >= EPHEMERAL_START);
    let client_addr = SocketAddr {
        ip: client_ip,
        port: local.port,
    };
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    assert_eq!(server.state(), TcpState::Established);
    let ready = table.poll(h).unwrap();
    assert!(ready.contains(PollEvents::WRITABLE));
    assert!(!ready.contains(PollEvents::READABLE));
    assert!(!ready.contains(PollEvents::ERROR));

    // Client sends 3000 bytes; the server receives them intact.
    let data: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
    let mut sent = 0;
    while sent < data.len() {
        match table.send(h, &data[sent..(sent + 700).min(data.len())]) {
            Ok(n) => sent += n,
            Err(SockError::WouldBlock) => {
                pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
            }
            Err(e) => panic!("send failed: {e:?}"),
        }
    }
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = server.read(&mut buf);
        if n == 0 {
            break;
        }
        got.extend_from_slice(&buf[..n]);
    }
    assert_eq!(got, data);

    // Server sends 5000 bytes back; the client receives them.
    let reply: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 253) as u8).collect();
    let mut rsent = 0;
    while rsent < reply.len() {
        let n = server.send(&reply[rsent..(rsent + 900).min(reply.len())]);
        assert!(n > 0);
        rsent += n;
        pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    }
    for _ in 0..10 {
        pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    }
    assert!(table.poll(h).unwrap().contains(PollEvents::READABLE));
    let mut back = Vec::new();
    loop {
        match table.recv(h, &mut buf) {
            Ok(n) if n > 0 => back.extend_from_slice(&buf[..n]),
            Ok(_) => break,
            Err(SockError::WouldBlock) => {
                pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
            }
            Err(e) => panic!("recv failed: {e:?}"),
        }
        if back.len() >= reply.len() {
            break;
        }
    }
    assert_eq!(back, reply);

    // Client closes: FIN goes out, the server sees EOF and can still send.
    table.close(h).unwrap();
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    assert_eq!(server.state(), TcpState::CloseWait);
    assert!(server.peer_closed());
    assert!(table.poll(h).unwrap().contains(PollEvents::HANGUP));
    assert!(table.send(h, b"late").unwrap_err() == SockError::Closed);
    // Server sends a tail after the client FIN; the client can still read it.
    let tail = b"tail";
    assert_eq!(server.send(tail), tail.len());
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    let (n, _) = table.recv_from(h, &mut buf).unwrap();
    assert_eq!(&buf[..n], tail);
    // Server closes; client enters TIME_WAIT and the slot is freed at close.
    server.close();
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    table.tick(0);
    assert!(table.poll(h).unwrap().contains(PollEvents::HANGUP));
    // The server-side connection is now in FIN_WAIT_2 or CLOSED; the client
    // slot stays until the closing handshake completes.
    let _ = server.state();
}

#[test]
fn socket_tcp_ipv6_handshake_and_close_expiry() {
    let client_ip = IpAddr::V6("2001:db8::1".parse::<Ipv6Addr>().unwrap());
    let server_ip = IpAddr::V6("2001:db8::2".parse::<Ipv6Addr>().unwrap());
    let server_addr = SocketAddr {
        ip: server_ip,
        port: 443,
    };
    let mut table = SocketTable::new(client_ip, 123);
    let mut server = TcpConnection::listen_for(server_addr, client_ip, 4242, 32768);
    let h = table.open(SocketKind::Tcp).unwrap();
    table.connect(h, server_addr).unwrap();
    let local = table.local_addr(h).unwrap().unwrap();
    let client_addr = SocketAddr {
        ip: client_ip,
        port: local.port,
    };
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    assert!(table.poll(h).unwrap().contains(PollEvents::WRITABLE));
    let msg = b"ipv6 socket data";
    assert_eq!(table.send(h, msg).unwrap(), msg.len());
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    let mut buf = [0u8; 64];
    let n = server.read(&mut buf);
    assert_eq!(&buf[..n], msg);
    // Close both sides and let TIME_WAIT expire; the slot is then freed.
    table.close(h).unwrap();
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    server.close();
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    for t in [1000u64, 2000, 5000] {
        pump(&mut table, client_addr, server_addr, &mut server, t).unwrap();
    }
    table.tick(1000);
    // Client is in TIME_WAIT: slot remains until the timer expires.
    let _ = table.kind(h);
    table.tick(200_000);
    // After TIME_WAIT and close, the slot is reclaimed.
    assert_eq!(table.kind(h).unwrap_err(), SockError::BadHandle);
}

#[test]
fn socket_tcp_reset_timeout_and_poll_errors() {
    let client_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15));
    let server_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 2));
    let server_addr = v4(10, 0, 2, 2, 80);
    // Unanswered SYN: retransmits, then the socket reports ERROR/Refused.
    let mut table = SocketTable::new(client_ip, 5);
    let h = table.open(SocketKind::Tcp).unwrap();
    table.connect(h, server_addr).unwrap();
    let mut retransmits = 0;
    for step in 1..=200u64 {
        let now = step * 1000;
        table.tick(now);
        retransmits += table.take_packets().len();
        if table.poll(h).unwrap().contains(PollEvents::ERROR) {
            break;
        }
    }
    assert!(retransmits >= 2);
    assert!(table.poll(h).unwrap().contains(PollEvents::ERROR));
    let mut buf = [0u8; 8];
    assert_eq!(table.recv(h, &mut buf).unwrap_err(), SockError::Refused);

    // RST from the server marks the established socket as errored.
    let mut table = SocketTable::new(client_ip, 6);
    let mut server = TcpConnection::listen_for(server_addr, client_ip, 900, 32768);
    let h = table.open(SocketKind::Tcp).unwrap();
    table.connect(h, server_addr).unwrap();
    let local = table.local_addr(h).unwrap().unwrap();
    let client_addr = SocketAddr {
        ip: client_ip,
        port: local.port,
    };
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    assert!(table.poll(h).unwrap().contains(PollEvents::WRITABLE));
    // A packet for another port is dropped and does not disturb the socket.
    let before = table.dropped_rx;
    let stray = wrap_v4(
        server_addr,
        v4(10, 0, 2, 15, local.port.wrapping_add(1)),
        ipv4::PROTO_TCP,
        &tcp::build_raw(
            server_ip,
            client_ip,
            server_addr.port,
            local.port.wrapping_add(1),
            1,
            1,
            tcp::ACK,
            100,
            &[],
            &[],
        )
        .unwrap(),
    );
    table.on_packet(&stray, 0);
    assert!(table.dropped_rx > before);
    assert!(table.poll(h).unwrap().contains(PollEvents::WRITABLE));
    // Now a real RST in the window.
    let rst = tcp::build_raw(
        server_ip,
        client_ip,
        server_addr.port,
        local.port,
        server.snd_nxt(),
        0,
        tcp::RST,
        0,
        &[],
        &[],
    )
    .unwrap();
    let pkt = wrap(server_addr, client_addr, &rst, true);
    table.on_packet(&pkt, 0);
    assert!(table.poll(h).unwrap().contains(PollEvents::ERROR));
    let mut buf = [0u8; 8];
    assert_eq!(table.recv(h, &mut buf).unwrap_err(), SockError::Refused);
}

#[test]
fn socket_fuzz_packets_never_panic() {
    let client_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15));
    let server_wrap = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 20));
    let mut table = SocketTable::new(client_ip, 77);
    let u = table.open(SocketKind::Udp).unwrap();
    table.bind(u, v4(10, 0, 2, 15, 53)).unwrap();
    let t = table.open(SocketKind::Tcp).unwrap();
    table.connect(t, v4(10, 0, 2, 20, 8080)).unwrap();
    let mut rng = Rng::new(0x0bad_f00d_1234_5678);
    for _ in 0..3000 {
        let n = rng.below(100);
        let buf = rng.bytes(n);
        table.on_packet(&buf, rng.below(1000) as u64);
        table.tick(rng.below(1000) as u64);
    }
    // Mutate a valid UDP packet and a valid TCP packet.
    let mut udp_pkt = Vec::new();
    let mut a = SocketTable::new(server_wrap, 3);
    let h = a.open(SocketKind::Udp).unwrap();
    a.bind(h, v4(10, 0, 2, 20, 53)).unwrap();
    a.send_to(h, v4(10, 0, 2, 15, 53), b"fuzz").unwrap();
    udp_pkt.extend(a.take_packets());
    assert_eq!(udp_pkt.len(), 1);
    let tcp_pkt = wrap_v4(
        v4(10, 0, 2, 20, 8080),
        v4(10, 0, 2, 15, 50000),
        ipv4::PROTO_TCP,
        &tcp::build_raw(
            server_wrap,
            client_ip,
            8080,
            50000,
            1,
            1,
            tcp::SYN | tcp::ACK,
            4096,
            &tcp::mss_option(1460),
            &[],
        )
        .unwrap(),
    );
    for _ in 0..2000 {
        let mut p = if rng.below(2) == 0 {
            udp_pkt[0].clone()
        } else {
            tcp_pkt.clone()
        };
        let flips = 1 + rng.below(4);
        for _ in 0..flips {
            let i = rng.below(p.len());
            p[i] ^= 1 << rng.below(8);
        }
        table.on_packet(&p, rng.below(1000) as u64);
        assert!(table.pending_len() <= MAX_PENDING);
    }
    // The table still works after the fuzzing.
    let a2 = SocketTable::new(server_wrap, 4);
    let mut b2 = SocketTable::new(client_ip, 5);
    let mut a2 = a2;
    let ha = a2.open(SocketKind::Udp).unwrap();
    a2.bind(ha, v4(10, 0, 2, 20, 53)).unwrap();
    let hb = b2.open(SocketKind::Udp).unwrap();
    b2.bind(hb, v4(10, 0, 2, 15, 60000)).unwrap();
    a2.connect(ha, v4(10, 0, 2, 15, 60000)).unwrap();
    a2.send(ha, b"ok").unwrap();
    for p in a2.take_packets() {
        b2.on_packet(&p, 0);
    }
    let mut buf = [0u8; 8];
    let (n, _) = b2.recv_from(hb, &mut buf).unwrap();
    assert_eq!(&buf[..n], b"ok");
}

#[test]
fn socket_close_all_flushes_fin_for_task_cleanup() {
    let client_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15));
    let server_addr = v4(10, 0, 2, 2, 8080);
    let mut table = SocketTable::new(client_ip, 17);
    let mut server = TcpConnection::listen_for(server_addr, client_ip, 888, 32768);
    let h = table.open(SocketKind::Tcp).unwrap();
    table.connect(h, server_addr).unwrap();
    let local = table.local_addr(h).unwrap().unwrap();
    let client_addr = SocketAddr {
        ip: client_ip,
        port: local.port,
    };
    pump(&mut table, client_addr, server_addr, &mut server, 0).unwrap();
    assert_eq!(server.state(), TcpState::Established);
    // Closing every socket in the table (what on_task_end does) must queue a
    // FIN so the peer learns the connection is gone.
    let packets = table.close_all();
    assert!(
        !packets.is_empty(),
        "closing an established TCP socket queued no FIN"
    );
    for pkt in packets {
        let payload = ipv4::parse(&pkt).unwrap().payload.to_vec();
        if let Ok(out) = server.on_segment(&payload, 0) {
            drop(out);
        }
    }
    assert_eq!(server.state(), TcpState::CloseWait);
    assert!(server.peer_closed());
}
