// SPDX-License-Identifier: Apache-2.0
//! Virtio-net driver (M7 T8).
//!
//! Uses the shared `zelqa_virtio_pci` framework. The driver reads its MAC from
//! the device config, sets up RX queue 0 and TX queue 1, posts an RX buffer,
//! notifies RX, sends one ARP request for the QEMU user-network gateway and
//! verifies the ARP reply. The test environment is QEMU's user network, whose
//! guest and gateway addresses are the documented defaults 10.0.2.15/10.0.2.2.
#![no_std]
#![no_main]

use core::ptr::read_volatile;
use zelqa_virtio::Buffer;
use zelqa_virtio_pci::{VirtioPci, Queue, alloc_dma, copy_out, rd8, submit_and_wait};

const NET_FEATURE_MAC: u64 = 1 << 5;
const RX_BUFFER: u32 = 2048;
const FRAME_AT: usize = 12;
const TX_FRAME: usize = 14 + 28;

fn read_mac(dev_cfg: u64) -> [u8; 6] {
    let mut mac = [0u8; 6];
    for (i, byte) in mac.iter_mut().enumerate() {
        *byte = rd8(dev_cfg + i as u64);
    }
    mac
}

fn run_driver(handle: u64) -> Result<(), &'static str> {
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
    let (rx_va, rx_pa) = alloc_dma(1)?;
    let (tx_va, tx_pa) = alloc_dma(1)?;

    // Post the receive buffer and explicitly notify RX queue 0.
    rx.queue
        .submit(&[Buffer::device_writes(rx_pa, RX_BUFFER)])
        .map_err(|_| "could not post the receive buffer")?;
    dev.notify_queue(0, &rx);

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
        &dev,
        &mut tx,
        1,
        &[Buffer::device_reads(tx_pa, (FRAME_AT + frame.len()) as u32)],
        gate,
        20_000_000,
    )?;
    let used = dev.wait_used(&mut rx, gate, 20_000_000)?;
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
    Ok(())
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
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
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
        match run_driver(handle) {
            Ok(()) => {
                zelqa_rt::say("driver-net-ok\n");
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
