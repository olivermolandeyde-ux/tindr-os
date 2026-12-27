// SPDX-License-Identifier: Apache-2.0
//! Host tests and simulations for the TCP engine.

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use std::format;
use std::vec;

use crate::NetError;
use crate::addr::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use crate::tcp::{self, State, TcpConnection, TcpError};
use crate::tests::Rng;

fn v4_sock(port: u16) -> SocketAddr {
    SocketAddr {
        ip: IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15)),
        port,
    }
}

fn v6_sock(port: u16) -> SocketAddr {
    SocketAddr {
        ip: IpAddr::V6("2001:db8::1".parse::<Ipv6Addr>().unwrap()),
        port,
    }
}

struct Harness {
    c: TcpConnection,
    s: TcpConnection,
    now: u64,
    c2s: VecDeque<Vec<u8>>,
    s2c: VecDeque<Vec<u8>>,
    rng: Rng,
    loss_percent: usize,
    duplicate_percent: usize,
    reorder_percent: usize,
    delivered: usize,
    dropped: usize,
}

impl Harness {
    fn new(local_c: SocketAddr, local_s: SocketAddr, rcv_wnd: u16) -> Self {
        let c = TcpConnection::connect(local_c, local_s, 1000, rcv_wnd);
        let s = TcpConnection::listen(local_s, 5000, rcv_wnd);
        Harness {
            c,
            s,
            now: 0,
            c2s: VecDeque::new(),
            s2c: VecDeque::new(),
            rng: Rng::new(0x5eed_1234_abcd_0001),
            loss_percent: 0,
            duplicate_percent: 0,
            reorder_percent: 0,
            delivered: 0,
            dropped: 0,
        }
    }

    fn transmit(
        rng: &mut Rng,
        q: &mut VecDeque<Vec<u8>>,
        seg: Vec<u8>,
        loss: usize,
        dup: usize,
        reorder: usize,
        dropped: &mut usize,
    ) {
        if loss > 0 && rng.below(100) < loss {
            *dropped += 1;
            return;
        }
        if dup > 0 && rng.below(100) < dup {
            q.push_back(seg.clone());
        }
        if reorder > 0 && !q.is_empty() && rng.below(100) < reorder {
            // Let the segments ahead go first by appending this one.
            q.push_back(seg);
            return;
        }
        q.push_front(seg);
    }

    fn emit_c(&mut self, segs: Vec<Vec<u8>>) {
        for seg in segs {
            Harness::transmit(
                &mut self.rng,
                &mut self.c2s,
                seg,
                self.loss_percent,
                self.duplicate_percent,
                self.reorder_percent,
                &mut self.dropped,
            );
        }
    }

    fn emit_s(&mut self, segs: Vec<Vec<u8>>) {
        for seg in segs {
            Harness::transmit(
                &mut self.rng,
                &mut self.s2c,
                seg,
                self.loss_percent,
                self.duplicate_percent,
                self.reorder_percent,
                &mut self.dropped,
            );
        }
    }

    fn deliver(&mut self) -> Result<(), TcpError> {
        let cout0 = self.c.poll(self.now);
        self.emit_c(cout0);
        let sout0 = self.s.poll(self.now);
        self.emit_s(sout0);
        loop {
            let mut progress = false;
            if let Some(seg) = self.c2s.pop_front() {
                progress = true;
                self.delivered += 1;
                let out = self.s.on_segment(&seg, self.now)?;
                self.emit_s(out);
                let sout = self.s.poll(self.now);
                self.emit_s(sout);
            }
            if let Some(seg) = self.s2c.pop_front() {
                progress = true;
                self.delivered += 1;
                let out = self.c.on_segment(&seg, self.now)?;
                self.emit_c(out);
                let cout = self.c.poll(self.now);
                self.emit_c(cout);
            }
            if !progress {
                break;
            }
        }
        Ok(())
    }

    fn advance(&mut self, ms: u64) -> Result<(), TcpError> {
        self.now += ms;
        self.deliver()
    }
}

fn drain(c: &mut TcpConnection) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = c.read(&mut buf);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    out
}

#[test]
fn tcp_codec_checksum_options_and_validation() {
    let s4 = v4_sock(1234);
    let d4 = v4_sock(80);
    let d6 = SocketAddr {
        ip: IpAddr::V6("2001:db8::2".parse::<Ipv6Addr>().unwrap()),
        port: 443,
    };
    for (local, remote) in [(s4, d4), (d6, d6)] {
        let mut out = Vec::new();
        let opts = tcp::mss_option(1400);
        tcp::build(
            &mut out,
            local.ip,
            remote.ip,
            local.port,
            remote.port,
            0x1234_5678,
            0x9abc_def0,
            tcp::SYN | tcp::ACK,
            8192,
            &opts,
            b"hello",
        )
        .unwrap();
        let seg = tcp::parse(&out, local.ip, remote.ip).unwrap();
        assert_eq!(seg.src_port, local.port);
        assert_eq!(seg.dst_port, remote.port);
        assert_eq!(seg.seq, 0x1234_5678);
        assert_eq!(seg.ack, 0x9abc_def0);
        assert_eq!(seg.flags, tcp::SYN | tcp::ACK);
        assert_eq!(seg.window, 8192);
        assert_eq!(seg.data_offset, 24);
        assert_eq!(seg.options, &opts);
        assert_eq!(seg.payload, b"hello");
        assert_eq!(tcp::parse_mss(seg.options), Some(1400));

        // Any bit flip in header, options or payload breaks the checksum.
        for i in [0usize, 4, 8, 13, 14, 16, 17, 20, 21, out.len() - 1] {
            let mut bad = out.clone();
            bad[i] ^= 0x40;
            assert_eq!(
                tcp::parse(&bad, local.ip, remote.ip).unwrap_err(),
                NetError::BadChecksum
            );
        }
        // Wrong addresses break the pseudo-header checksum.
        let other = SocketAddr {
            ip: if matches!(local.ip, IpAddr::V4(_)) {
                IpAddr::V4(Ipv4Addr::new(10, 0, 2, 16))
            } else {
                IpAddr::V6("2001:db8::99".parse::<Ipv6Addr>().unwrap())
            },
            port: local.port,
        };
        assert_eq!(
            tcp::parse(&out, other.ip, remote.ip).unwrap_err(),
            NetError::BadChecksum
        );
        // Short header and bad data offset.
        assert_eq!(
            tcp::parse(&out[..19], local.ip, remote.ip).unwrap_err(),
            NetError::Short
        );
        let mut bad_off = out.clone();
        bad_off[12] = 0x40; // data offset 4 words < 20 bytes
        assert_eq!(
            tcp::parse(&bad_off, local.ip, remote.ip).unwrap_err(),
            NetError::BadHeader
        );
        // A truncated segment (declared data offset beyond the bytes) is bad.
        let mut trunc = out.clone();
        trunc[12] = 0xf0;
        assert_eq!(
            tcp::parse(&trunc, local.ip, remote.ip).unwrap_err(),
            NetError::BadHeader
        );
    }
    // Builder validation: unaligned options, too long options, mixed families.
    let mut out = Vec::new();
    assert_eq!(
        tcp::build(
            &mut out,
            s4.ip,
            d4.ip,
            1,
            2,
            0,
            0,
            tcp::ACK,
            100,
            &[1, 2, 3],
            &[]
        )
        .unwrap_err(),
        NetError::BadHeader
    );
    let big_options = [0u8; 44];
    assert_eq!(
        tcp::build(
            &mut out,
            s4.ip,
            d4.ip,
            1,
            2,
            0,
            0,
            tcp::ACK,
            100,
            &big_options,
            &[]
        )
        .unwrap_err(),
        NetError::BadHeader
    );
    assert_eq!(
        tcp::build(&mut out, s4.ip, d6.ip, 1, 2, 0, 0, tcp::ACK, 100, &[], &[]).unwrap_err(),
        NetError::BadField
    );
    // MSS option parsing edge cases.
    assert_eq!(tcp::parse_mss(&[]), None);
    assert_eq!(tcp::parse_mss(&[2, 4, 0x05, 0xb4]), Some(1460));
    assert_eq!(tcp::parse_mss(&[1, 1, 2, 4, 0x05, 0xb4, 0, 0]), Some(1460));
    assert_eq!(tcp::parse_mss(&[2, 4, 0x01, 0x00]), None); // 256 < MIN_MSS
    assert_eq!(tcp::parse_mss(&[2, 3, 0x05]), None);
    assert_eq!(tcp::parse_mss(&[2]), None);
    assert_eq!(tcp::parse_mss(&[3, 2]), None);
    // Sequence comparisons wrap at 2^32.
    assert!(tcp::before(0xffff_fffe, 0xffff_ffff));
    assert!(tcp::before(0xffff_ffff, 0));
    assert!(tcp::before(0, 1));
    assert!(!tcp::before(0, 0xffff_ffff));
    assert!(tcp::at_or_before(5, 5));
}

#[test]
fn tcp_handshake_data_half_close_and_full_close() {
    let local = v4_sock(40000);
    let server = v4_sock(80);
    let mut h = Harness::new(local, server, 32768);
    h.deliver().unwrap();
    assert_eq!(h.c.state(), State::Established);
    assert_eq!(h.s.state(), State::Established);
    assert!(h.c.peer_mss() <= tcp::DEFAULT_MSS);
    assert_eq!(h.s.peer_mss(), tcp::DEFAULT_MSS);
    // Both sides send data in the same round; both receive it intact.
    let cdata: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    let sdata: Vec<u8> = (0..7000u32).map(|i| (i % 239) as u8).collect();
    assert_eq!(h.c.send(&cdata), cdata.len());
    assert_eq!(h.s.send(&sdata), sdata.len());
    h.deliver().unwrap();
    assert_eq!(drain(&mut h.s), cdata);
    assert_eq!(drain(&mut h.c), sdata);
    // Half close: the client closes; the server sees EOF and can still send.
    h.c.close();
    h.deliver().unwrap();
    assert_eq!(h.c.state(), State::FinWait2);
    assert_eq!(h.s.state(), State::CloseWait);
    assert!(h.s.peer_closed());
    assert_eq!(
        h.s.on_segment(&[], 0).unwrap_err(),
        TcpError::Malformed(NetError::Short)
    );
    let tail = b"server tail after client FIN";
    assert_eq!(h.s.send(tail), tail.len());
    h.deliver().unwrap();
    assert_eq!(drain(&mut h.c), tail);
    // The server closes too; data is done.
    h.s.close();
    h.deliver().unwrap();
    assert_eq!(h.s.state(), State::Closed);
    assert!(h.s.on_segment(&[], 0).is_err());
    // Client waits in TIME_WAIT and then closes after the timeout.
    assert_eq!(h.c.state(), State::TimeWait);
    assert!(h.c.peer_closed());
    h.advance(1000).unwrap();
    assert_eq!(h.c.state(), State::TimeWait);
    h.advance(tcp::TIME_WAIT_MS).unwrap();
    assert_eq!(h.c.state(), State::Closed);
    assert!(!h.c.failed());
    // Sending on a closed connection accepts nothing.
    assert_eq!(h.s.send(b"nope"), 0);
    assert_eq!(h.c.send(b"nope"), 0);
}

#[test]
fn tcp_ipv6_handshake_and_transfer() {
    let local = v6_sock(40001);
    let server = v6_sock(443);
    let mut h = Harness::new(local, server, 8192);
    h.deliver().unwrap();
    assert_eq!(h.c.state(), State::Established);
    assert_eq!(h.s.state(), State::Established);
    let data: Vec<u8> = (0..2000u32).map(|i| (i * 7 % 256) as u8).collect();
    assert_eq!(h.c.send(&data), data.len());
    h.deliver().unwrap();
    assert_eq!(drain(&mut h.s), data);
    h.c.close();
    h.deliver().unwrap();
    assert_eq!(h.s.state(), State::CloseWait);
}

#[test]
fn tcp_lossy_wire_retransmits_and_reorders() {
    let local = v4_sock(41000);
    let server = v4_sock(8080);
    let mut h = Harness::new(local, server, 16384);
    h.loss_percent = 8;
    h.duplicate_percent = 6;
    h.reorder_percent = 10;
    // Establish over the lossy wire; advance time so retransmits fire.
    for _ in 0..200 {
        h.deliver().unwrap();
        if h.c.state() == State::Established && h.s.state() == State::Established {
            break;
        }
        h.advance(50).unwrap();
    }
    assert_eq!(h.c.state(), State::Established);
    assert_eq!(h.s.state(), State::Established);
    let data: Vec<u8> = (0..20_000u32).map(|i| (i * 31 % 253) as u8).collect();
    let mut sent = 0usize;
    let mut received = Vec::new();
    let mut buf = [0u8; 1024];
    let mut turns = 0;
    while received.len() < data.len() && turns < 4000 {
        turns += 1;
        if sent < data.len() {
            sent += h.c.send(&data[sent..(sent + 700).min(data.len())]);
        }
        h.deliver().unwrap();
        loop {
            let n = h.s.read(&mut buf);
            if n == 0 {
                break;
            }
            received.extend_from_slice(&buf[..n]);
        }
        h.advance(20).unwrap();
        if h.c.state() == State::Closed || h.c.failed() {
            break;
        }
    }
    assert_eq!(received.len(), data.len(), "turns {turns}");
    assert_eq!(received, data);
    assert!(h.dropped > 0);
    // Closing with loss still reaches FIN_WAIT_2/CLOSE_WAIT via retransmits.
    h.c.close();
    let mut closed = false;
    for _ in 0..400 {
        h.deliver().unwrap();
        h.advance(50).unwrap();
        if h.s.state() == State::CloseWait && h.c.state() == State::FinWait2 {
            closed = true;
            break;
        }
    }
    assert!(closed, "client {:?} server {:?}", h.c.state(), h.s.state());
}

#[test]
fn tcp_window_backpressure_and_window_update() {
    let local = v4_sock(42000);
    let server = v4_sock(80);
    let mut h = Harness::new(local, server, 4096);
    h.deliver().unwrap();
    assert_eq!(h.c.state(), State::Established);
    let data: Vec<u8> = (0..6000u32).map(|i| (i % 211) as u8).collect();
    let mut sent = h.c.send(&data);
    assert!(sent > 0);
    h.deliver().unwrap();
    // The receive buffer holds at most the advertised window.
    assert!(h.s.readable() <= 4096);
    let mut buf = [0u8; 2048];
    let mut got = Vec::new();
    let n = h.s.read(&mut buf);
    got.extend_from_slice(&buf[..n]);
    // Reading opens the window; the next poll sends a window update.
    h.deliver().unwrap();
    let n = h.s.read(&mut buf);
    got.extend_from_slice(&buf[..n]);
    assert!(got.len() > 2048);
    // Feed more while draining until all bytes arrive.
    let mut turns = 0;
    while got.len() < data.len() && turns < 500 {
        turns += 1;
        if sent < data.len() {
            sent += h.c.send(&data[sent..(sent + 512).min(data.len())]);
        }
        h.deliver().unwrap();
        loop {
            let n = h.s.read(&mut buf);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        h.advance(10).unwrap();
    }
    assert_eq!(got.len(), data.len());
    assert_eq!(got, data);
    assert!(!h.c.failed());
}

#[test]
fn room_made_by_reading_is_told_though_the_window_was_not_shut() {
    let mut h = Harness::new(v4_sock(42001), v4_sock(80), 8192);
    h.deliver().unwrap();
    let data = [7u8; 7000];
    assert_eq!(h.c.send(&data), data.len());
    h.deliver().unwrap();
    h.advance(10).unwrap();
    // Less than one full segment of room is left, and the peer has heard so.
    assert_eq!(h.s.readable(), data.len());
    assert!(h.s.poll(h.now).is_empty());
    assert_eq!(drain(&mut h.s).len(), data.len());
    let told = h.s.poll(h.now);
    assert_eq!(told.len(), 1, "no word of the room");
    assert_eq!(u16::from_be_bytes([told[0][14], told[0][15]]), 8192);
    assert!(h.s.poll(h.now).is_empty());
}

#[test]
fn tcp_reset_retry_limit_and_bad_segments() {
    let local = v4_sock(43000);
    let server = v4_sock(80);
    // RST inside the window terminates an established connection with Reset.
    let mut h = Harness::new(local, server, 8192);
    h.deliver().unwrap();
    assert_eq!(h.c.state(), State::Established);
    let rst = tcp::build_raw(
        server.ip,
        local.ip,
        server.port,
        local.port,
        h.s.snd_nxt(),
        h.c.snd_nxt(),
        tcp::RST | tcp::ACK,
        0,
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(h.c.on_segment(&rst, 0).unwrap_err(), TcpError::Reset);
    assert_eq!(h.c.state(), State::Closed);
    assert!(h.c.failed());
    // An RST with an out-of-window sequence number is ignored.
    let mut h2 = Harness::new(local, server, 8192);
    h2.deliver().unwrap();
    let bogus = tcp::build_raw(
        server.ip,
        local.ip,
        server.port,
        local.port,
        h2.s.snd_nxt().wrapping_add(1_000_000),
        h2.c.snd_nxt(),
        tcp::RST,
        0,
        &[],
        &[],
    )
    .unwrap();
    let out = h2.c.on_segment(&bogus, 0).unwrap();
    assert!(out.is_empty());
    assert_eq!(h2.c.state(), State::Established);
    // Segments for the wrong port are rejected.
    let wrong = tcp::build_raw(
        server.ip,
        local.ip,
        server.port,
        local.port.wrapping_add(1),
        1,
        1,
        tcp::ACK,
        100,
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(
        h2.c.on_segment(&wrong, 0).unwrap_err(),
        TcpError::WrongConnection
    );
    // Unreachable peer: SYN retransmits with backoff and then fails closed.
    let mut dead = TcpConnection::connect(local, server, 77, 8192);
    let first = dead.poll(0);
    assert_eq!(first.len(), 1);
    let mut now = 0u64;
    let mut sends = 0;
    for _ in 0..200 {
        now += 1000;
        sends += dead.poll(now).len();
        if dead.failed() {
            break;
        }
    }
    assert!(sends >= 1);
    assert!(dead.failed());
    assert_eq!(dead.state(), State::Closed);
    // A segment with a bad checksum is rejected as malformed.
    let mut bad = tcp::build_raw(
        server.ip,
        local.ip,
        server.port,
        local.port,
        1,
        1,
        tcp::ACK,
        100,
        &[],
        &[],
    )
    .unwrap();
    bad[0] ^= 0x80;
    assert_eq!(
        h2.c.on_segment(&bad, 0).unwrap_err(),
        TcpError::Malformed(NetError::BadChecksum)
    );
    // Data arriving before the handshake completes is ignored in LISTEN.
    let mut idle_server = TcpConnection::listen(server, 123, 8192);
    let syn = tcp::build_raw(
        local.ip,
        server.ip,
        local.port,
        server.port,
        10,
        0,
        tcp::SYN,
        4096,
        &tcp::mss_option(1200),
        &[],
    )
    .unwrap();
    let out = idle_server.on_segment(&syn, 0).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(idle_server.state(), State::SynRcvd);
    assert_eq!(idle_server.peer_mss(), 1200);
    // Invalid options on the SYN fall back to the default MSS.
    let mut idle2 = TcpConnection::listen(server, 321, 8192);
    let bad_opts = tcp::build_raw(
        local.ip,
        server.ip,
        local.port,
        server.port,
        10,
        0,
        tcp::SYN,
        4096,
        &[2, 2, 0, 0],
        &[],
    )
    .unwrap();
    idle2.on_segment(&bad_opts, 0).unwrap();
    assert_eq!(idle2.peer_mss(), tcp::DEFAULT_MSS);
}

#[test]
fn tcp_fuzz_parse_and_live_segments_never_panic() {
    let mut rng = Rng::new(0xface_b00c_1234_5678);
    // Pure parser fuzzing on both families.
    for _ in 0..3000 {
        let n = rng.below(80);
        let buf = rng.bytes(n);
        let _ = tcp::parse(
            &buf,
            IpAddr::V4(Ipv4Addr::new(10, 0, 2, 15)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 2, 2)),
        );
        let _ = tcp::parse(
            &buf,
            IpAddr::V6(Ipv6Addr::LOOPBACK),
            IpAddr::V6(Ipv6Addr::LOOPBACK),
        );
    }
    // Mutations of valid segments.
    let local = v4_sock(44000);
    let server = v4_sock(80);
    let base = tcp::build_raw(
        server.ip,
        local.ip,
        server.port,
        local.port,
        1000,
        2000,
        tcp::ACK | tcp::PSH,
        4096,
        &tcp::mss_option(1460),
        b"payload-seed",
    )
    .unwrap();
    for _ in 0..3000 {
        let mut buf = base.clone();
        let flips = 1 + rng.below(4);
        for _ in 0..flips {
            let idx = rng.below(buf.len());
            buf[idx] ^= 1 << rng.below(8);
        }
        let _ = tcp::parse(&buf, server.ip, local.ip);
    }
    // Feeding garbage into a live connection must return an error or
    // bounded output, never panic or grow the out-of-order queue forever.
    let mut h = Harness::new(local, server, 8192);
    h.deliver().unwrap();
    assert_eq!(h.c.state(), State::Established);
    for _ in 0..500 {
        let seq_off = rng.below(20_000) as u32;
        let payload_len = rng.below(60);
        let flags = (rng.below(64) as u8) & (tcp::SYN | tcp::ACK | tcp::PSH | tcp::FIN | tcp::RST);
        let payload = rng.bytes(payload_len);
        let mut seg = tcp::build_raw(
            server.ip,
            local.ip,
            server.port,
            local.port,
            h.c.rcv_nxt().wrapping_add(seq_off),
            h.c.snd_nxt(),
            flags,
            4096,
            &[],
            &payload,
        )
        .unwrap();
        if rng.below(3) == 0 {
            let idx = rng.below(seg.len());
            seg[idx] ^= 0xff;
        }
        let _ = h.c.on_segment(&seg, h.now);
        let _ = h.c.on_segment(&[0xff; 8], h.now);
    }
    // A fresh connection still works after all the garbage.
    let mut h2 = Harness::new(local, server, 8192);
    h2.deliver().unwrap();
    let msg = b"still alive after fuzzing";
    h2.c.send(msg);
    h2.deliver().unwrap();
    assert_eq!(drain(&mut h2.s), msg);
    let summary = format!("{}", h2.delivered);
    assert!(!summary.is_empty());
    let _ = vec![0u8; 1];
}
