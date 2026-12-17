// SPDX-License-Identifier: Apache-2.0
//! Virtio-input driver (M7 T10).
//!
//! Uses the shared `zelqa_virtio_pci` framework. The driver opens the virtio
//! keyboard and mouse functions (both 1af4:1052, told apart by EV_BITS for
//! EV_REL), sets up one event queue per device with eight 8-byte event
//! buffers, announces readiness, verifies key code 30 (KEY_A) and relative X
//! movement (code 0), and reports `driver-input-ok`.
#![no_std]
#![no_main]

use core::ptr::read_volatile;
use zelqa_virtio::Buffer;
use zelqa_virtio_pci::{Queue, VirtioPci, alloc_dma, rd8, wr8};

const EVENT_BYTES: u32 = 8;
const EVENT_BUFFERS: usize = 8;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const KEY_A: u16 = 30;
const REL_X: u16 = 0;

struct Input {
    dev: VirtioPci,
    queue: Queue,
    gate: Option<u64>,
    rx_va: u64,
    rx_pa: u64,
}

impl Input {
    fn poll_event(&mut self) -> Option<(u16, u16, u32)> {
        let used = match self.queue.queue.poll_used() {
            Ok(Some(used)) => used,
            Ok(None) => None?,
            Err(_) => return None,
        };
        self.dev.ack_irq();
        let offset = usize::from(used.id) * EVENT_BYTES as usize;
        if offset + EVENT_BYTES as usize > 4096 {
            return None;
        }
        let mut raw = [0u8; EVENT_BYTES as usize];
        // SAFETY: the event buffer is mapped into this Task and written by the device.
        unsafe {
            let p = (self.rx_va as *const u8).add(offset);
            for (i, b) in raw.iter_mut().enumerate() {
                *b = read_volatile(p.add(i));
            }
        }
        // Re-post the buffer this event came from so the queue stays populated.
        let pa = self.rx_pa + offset as u64;
        let _ = self.queue.queue.submit(&[Buffer::device_writes(pa, EVENT_BYTES)]);
        self.dev.notify_queue(0, &self.queue);
        let kind = u16::from_le_bytes([raw[0], raw[1]]);
        let code = u16::from_le_bytes([raw[2], raw[3]]);
        let value = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        Some((kind, code, value))
    }
}

/// Queries EV_BITS for EV_REL: only the mouse has relative axes.
fn input_is_mouse(dev: &VirtioPci) -> bool {
    let cfg = dev.device();
    wr8(cfg, 0x11); // VIRTIO_INPUT_CFG_EV_BITS
    wr8(cfg + 1, EV_REL as u8);
    let size = rd8(cfg + 2);
    size > 0 && (rd8(cfg + 8) & 0x01) != 0
}

fn setup_device(handle: u64) -> Result<(Input, bool), &'static str> {
    let mut dev = VirtioPci::open(handle)?;
    let mouse = input_is_mouse(&dev);
    dev.begin()?;
    dev.negotiate(zelqa_virtio::FEATURE_VERSION_1)?;
    let queue = dev.setup_queue(0, EVENT_BUFFERS as u16)?;
    dev.driver_ok()?;
    let gate = dev.irq_gate();
    let (rx_va, rx_pa) = alloc_dma(1)?;
    let mut input = Input {
        dev,
        queue,
        gate,
        rx_va,
        rx_pa,
    };
    for i in 0..EVENT_BUFFERS {
        input
            .queue
            .queue
            .submit(&[Buffer::device_writes(
                rx_pa + (i * EVENT_BYTES as usize) as u64,
                EVENT_BYTES,
            )])
            .map_err(|_| "could not post an event buffer")?;
    }
    input.dev.notify_queue(0, &input.queue);
    Ok((input, mouse))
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
    let mut keyboard: Option<Input> = None;
    let mut mouse: Option<Input> = None;
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        let rc = zelqa_rt::dev_list(index, &mut info);
        if rc != 0 {
            break;
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || info.device != 0x1052 {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match setup_device(handle) {
            Ok((input, is_mouse)) => {
                if is_mouse && mouse.is_none() {
                    mouse = Some(input);
                } else if !is_mouse && keyboard.is_none() {
                    keyboard = Some(input);
                }
            }
            Err(why) => report_bad(why),
        }
    }
    let (Some(mut keyboard), Some(mut mouse)) = (keyboard, mouse) else {
        loop {
            zelqa_rt::yield_now();
        }
    };
    let _ = (keyboard.gate, mouse.gate);
    zelqa_rt::say("driver-input-ready\n");
    let mut key_ok = false;
    let mut mouse_ok = false;
    loop {
        if let Some((kind, code, value)) = keyboard.poll_event()
            && !key_ok
            && kind == EV_KEY
            && code == KEY_A
            && value == 1
        {
            key_ok = true;
        }
        if let Some((kind, code, value)) = mouse.poll_event()
            && !mouse_ok
            && kind == EV_REL
            && code == REL_X
            && value != 0
        {
            mouse_ok = true;
        }
        keyboard.dev.ack_irq();
        mouse.dev.ack_irq();
        if key_ok && mouse_ok {
            zelqa_rt::say("driver-input-ok\n");
            loop {
                zelqa_rt::yield_now();
            }
        }
        zelqa_rt::yield_now();
    }
}
