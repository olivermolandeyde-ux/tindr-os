// SPDX-License-Identifier: Apache-2.0
//! Virtio-net driver (M7 T8, extended in M13 T7).
//!
//! Uses the shared `zelqa_virtio_pci` framework. The driver reads its MAC from
//! the device config, sets up RX queue 0 and TX queue 1, verifies the device
//! with one ARP exchange against the QEMU user-network gateway (the M7 test),
//! then registers the NIC with the kernel stack and pumps Ethernet frames in
//! both directions: received frames go to `SYS_NET_RX`, queued kernel frames
//! are copied into the transmit buffer and submitted.
#![no_std]
#![no_main]

use core::ptr::read_volatile;
use zelqa_virtio::Buffer;
use zelqa_virtio_pci::{VirtioPci, Queue, alloc_dma, copy_out, rd8, submit_and_wait};

const NET_FEATURE_MAC: u64 = 1 << 5;
const RX_BUFFER: u32 = 2048;
const FRAME_AT: usize = 12;
const TX_FRAME: usize = 14 + 28;
const RX_COUNT: usize = 8;

fn read_mac(dev_cfg: u64) -> [u8; 6] {
    let mut mac = [0u8; 6];
    for (i, byte) in mac.iter_mut().enumerate() {
        *byte = rd8(dev_cfg + i as u64);
    }
    mac
}

/// How long the pump sleeps when there was nothing to do, and after much of nothing.
const SOON_NS: u64 = 5_000_000;
const LATER_NS: u64 = 50_000_000;
/// Rounds with nothing to do before it sleeps the longer time.
const CALM: u32 = 200;

#[allow(clippy::too_many_arguments)]
fn self_test(
    dev: &mut VirtioPci,
    mac: &[u8; 6],
    rx: &mut Queue,
    tx: &mut Queue,
    (rx_va, rx_pa): (u64, u64),
    (tx_va, tx_pa): (u64, u64),
    gate: Option<u64>,
) -> Result<(), &'static str> {
    // M7 check: post the receive buffer, send one ARP request and check the reply.
    rx.queue
        .submit(&[Buffer::device_writes(rx_pa, RX_BUFFER)])
        .map_err(|_| "could not post the receive buffer")?;
    dev.notify_queue(0, rx);

    let frame = [
        // Ethernet header: broadcast destination, our MAC, ARP ethertype.
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], 0x08,
        0x06, // ARP: Ethernet/IPv4 request.
        0x00, 0x01, 0x08, 0x00, 0x06, 0x04, 0x00, 0x01, // Sender hardware address.
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], // Sender protocol address 10.0.2.15.
        10, 0, 2, 15, // Target hardware address (unknown).
        0, 0, 0, 0, 0, 0, // Target protocol address 10.0.2.2 (QEMU user-network gateway).
        10, 0, 2, 2,
    ];
    debug_assert_eq!(frame.len(), TX_FRAME);
    let mut tx_bytes = [0u8; FRAME_AT + TX_FRAME];
    tx_bytes[FRAME_AT..].copy_from_slice(&frame);
    copy_out(tx_va, &tx_bytes);
    submit_and_wait(
        dev,
        tx,
        1,
        &[Buffer::device_reads(tx_pa, (FRAME_AT + frame.len()) as u32)],
        gate,
        20_000_000,
    )?;
    let used = dev.wait_used(rx, gate, 20_000_000)?;
    if used.written < (FRAME_AT + TX_FRAME) as u32 {
        return Err("virtio-net reply was too short");
    }
    // SAFETY: the receive buffer is mapped into this Task and written by the device.
    let at = |off: usize| -> u8 { unsafe { read_volatile((rx_va as *const u8).add(off)) } };
    if at(FRAME_AT + 12) != 0x08 || at(FRAME_AT + 13) != 0x06 {
        return Err("the reply was not an ARP packet");
    }
    if at(FRAME_AT + 14 + 6) != 0 || at(FRAME_AT + 14 + 7) != 2 {
        return Err("the reply was not an ARP answer");
    }
    if [at(FRAME_AT + 14 + 14), at(FRAME_AT + 14 + 15), at(FRAME_AT + 14 + 16), at(FRAME_AT + 14 + 17)]
        != [10, 0, 2, 2]
    {
        return Err("the ARP reply came from the wrong address");
    }
    for (i, byte) in mac.iter().enumerate() {
        if at(FRAME_AT + 14 + 18 + i) != *byte {
            return Err("the ARP reply was not addressed to our MAC");
        }
    }
    if [at(FRAME_AT + 14 + 24), at(FRAME_AT + 14 + 25), at(FRAME_AT + 14 + 26), at(FRAME_AT + 14 + 27)]
        != [10, 0, 2, 15]
    {
        return Err("the ARP reply was for another address");
    }
    zelqa_rt::say("driver-net-ok\n");

    Ok(())
}

fn run_driver(handle: u64, normal: bool) -> Result<(), &'static str> {
    let mut dev = VirtioPci::open(handle)?;
    let mac = read_mac(dev.device());
    if mac == [0u8; 6] {
        return Err("virtio-net has no MAC address");
    }
    dev.begin()?;
    let offered = dev.device_features();
    let mut wanted = zelqa_virtio::FEATURE_VERSION_1;
    if offered & NET_FEATURE_MAC != 0 {
        wanted |= NET_FEATURE_MAC;
    }
    dev.negotiate(wanted)?;
    if dev.num_queues() < 2 {
        return Err("virtio-net needs a receive and a transmit queue");
    }
    let mut rx: Queue = dev.setup_queue(0, 8)?;
    let mut tx: Queue = dev.setup_queue(1, 8)?;
    dev.driver_ok()?;
    let gate = dev.irq_gate();
    // Four contiguous pages hold eight 2 KiB receive buffers.
    let (rx_va, rx_pa) = alloc_dma((RX_COUNT * RX_BUFFER as usize / 4096) as u64)?;
    let (tx_va, tx_pa) = alloc_dma(1)?;

    // The self-test boots check the device against QEMU's gateway first. On a normal
    // boot the network is whatever it is, and DHCP finds out.
    if !normal {
        self_test(&mut dev, &mac, &mut rx, &mut tx, (rx_va, rx_pa), (tx_va, tx_pa), gate)?;
    }

    // M13: register the NIC with the kernel stack and pump frames.
    if zelqa_rt::net_open(&mac) != 0 {
        return Err("the kernel refused the network device");
    }
    let mut slot_of = [0xFFu8; 8];
    for slot in 0..RX_COUNT {
        let buf = Buffer::device_writes(rx_pa + (slot * RX_BUFFER as usize) as u64, RX_BUFFER);
        let head = rx
            .queue
            .submit(&[buf])
            .map_err(|_| "could not post receive buffers")?;
        if (head as usize) < slot_of.len() {
            slot_of[head as usize] = slot as u8;
        }
    }
    dev.notify_queue(0, &rx);

    let mut rx_frame = [0u8; RX_BUFFER as usize];
    // The device's interrupt rings here, and so does an alarm: what the kernel wants
    // sent, and its timers, are looked at when it wakes.
    let bell = gate.or_else(|| {
        let made = zelqa_rt::gate_create();
        (made < u64::MAX - 64).then_some(made)
    });
    let mut quiet = 0u32;
    loop {
        let mut progress = false;
        // Forward every completed receive buffer to the kernel stack.
        loop {
            match rx.queue.poll_used() {
                Ok(Some(done)) => {
                    progress = true;
                    dev.ack_irq();
                    let head = done.id as usize;
                    let slot = slot_of.get(head).copied().unwrap_or(0xFF) as usize;
                    if done.written >= FRAME_AT as u32 && slot < RX_COUNT {
                        let len = (done.written as usize - FRAME_AT)
                            .min(RX_BUFFER as usize - FRAME_AT);
                        // SAFETY: the slot lies inside the mapped DMA region.
                        for (i, byte) in rx_frame[..len].iter_mut().enumerate() {
                            *byte = unsafe {
                                read_volatile((rx_va as *const u8).add(slot * RX_BUFFER as usize + FRAME_AT + i))
                            };
                        }
                        let _ = zelqa_rt::net_rx(&rx_frame[..len]);
                    }
                    if slot < RX_COUNT {
                        let buf = Buffer::device_writes(
                            rx_pa + (slot * RX_BUFFER as usize) as u64,
                            RX_BUFFER,
                        );
                        if let Ok(new_head) = rx.queue.submit(&[buf])
                            && (new_head as usize) < slot_of.len()
                        {
                            slot_of[new_head as usize] = slot as u8;
                        }
                        dev.notify_queue(0, &rx);
                    }
                }
                Ok(None) => break,
                Err(_) => return Err("virtqueue used ring was corrupt"),
            }
        }
        // Transmit every frame the kernel has queued.
        loop {
            let n = zelqa_rt::net_tx(&mut rx_frame);
            if n == 0 || n >= u64::MAX - 64 {
                break;
            }
            progress = true;
            let len = n as usize;
            if len + FRAME_AT > RX_BUFFER as usize {
                continue;
            }
            copy_out(tx_va + FRAME_AT as u64, &rx_frame[..len]);
            submit_and_wait(
                &dev,
                &mut tx,
                1,
                &[Buffer::device_reads(tx_pa, (FRAME_AT + len) as u32)],
                None,
                1_000_000,
            )?;
        }
        // Let kernel timers (DHCP, ARP, TCP) run even when the NIC is idle.
        let _ = zelqa_rt::net_rx(&[]);
        quiet = if progress { 0 } else { quiet.saturating_add(1) };
        match bell {
            Some(bell) if normal && !progress => {
                let wait = if quiet < CALM { SOON_NS } else { LATER_NS };
                if zelqa_rt::alarm(bell, wait) == 0 {
                    let mut message = [0u8; 16];
                    let _ = zelqa_rt::recv(bell, &mut message);
                    dev.ack_irq();
                } else {
                    zelqa_rt::yield_now();
                }
            }
            _ if !progress => zelqa_rt::yield_now(),
            _ => {}
        }
    }
}

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"driver-bad: ";
    buf[..prefix.len()].copy_from_slice(prefix);
    let bytes = why.as_bytes();
    let n = bytes.len().min(buf.len() - prefix.len() - 1);
    buf[prefix.len()..prefix.len() + n].copy_from_slice(&bytes[..n]);
    buf[prefix.len() + n] = b'\n';
    let _ = zelqa_rt::write(&buf[..prefix.len() + n + 1]);
    zelqa_rt::exit_now(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let normal = (a0 >> 34) & 1 != 0;
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        let rc = zelqa_rt::dev_list(index, &mut info);
        if rc == zelqa_rt::ERR_NOT_FOUND {
            break;
        }
        if rc != 0 {
            break;
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || (info.device != 0x1000 && info.device != 0x1041) {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match run_driver(handle, normal) {
            Ok(()) => {
                loop {
                    zelqa_rt::yield_now();
                }
            }
            Err(why) => report_bad(why),
        }
    }
    loop {
        zelqa_rt::yield_now();
    }
}
