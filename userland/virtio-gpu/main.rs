// SPDX-License-Identifier: Apache-2.0
//! Virtio-gpu driver (M7 T9).
//!
//! Uses the shared `zelqa_virtio_pci` framework. It questions the display
//! resolution (and EDID when offered), creates a small 2D resource, attaches a
//! DMA backing and flushes it through the control queue.
#![no_std]
#![no_main]

use core::ptr::write_volatile;
use core::sync::atomic::{Ordering, fence};
use zelqa_virtio::Buffer;
use zelqa_virtio_pci::{Queue, VirtioPci, alloc_dma, copy_in, copy_out, submit_and_wait};

const GPU_FEATURE_EDID: u64 = 1 << 1;
const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;
const RESP_OK_EDID: u32 = 0x1104;
const REQ_AT: usize = 0;
const RESP_AT: u64 = 1024;
const RESP_LEN: usize = 2048;
const RESOURCE_ID: u32 = 1;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const BPP: u32 = 4;
const BACKING_PAGES: u64 = 4;

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

struct Gpu {
    dev: VirtioPci,
    queue: Queue,
    gate: Option<u64>,
    req_va: u64,
    req_pa: u64,
}

impl Gpu {
    /// Copies a command into the request slot, submits it with a response
    /// buffer, rings the control queue and returns the response type.
    fn command(&mut self, request: &[u8], resp_len: usize) -> Result<u32, &'static str> {
        if request.len() > RESP_AT as usize || resp_len > RESP_LEN {
            return Err("virtio-gpu request too large");
        }
        copy_out(self.req_va + REQ_AT as u64, request);
        // SAFETY: the response area is inside the mapped request DMA page.
        unsafe {
            for i in 0..resp_len {
                write_volatile(
                    (self.req_va as *mut u8).add(RESP_AT as usize + i),
                    0,
                );
            }
        }
        fence(Ordering::SeqCst);
        submit_and_wait(
            &self.dev,
            &mut self.queue,
            0,
            &[
                Buffer::device_reads(self.req_pa + REQ_AT as u64, request.len() as u32),
                Buffer::device_writes(self.req_pa + RESP_AT, resp_len as u32),
            ],
            self.gate,
            20_000_000,
        )?;
        fence(Ordering::SeqCst);
        // SAFETY: the response lives in the mapped request DMA page.
        let resp = unsafe {
            core::slice::from_raw_parts((self.req_va as *const u8).add(RESP_AT as usize), resp_len)
        };
        Ok(u32_at(resp, 0))
    }

    fn read_resp(&self, out: &mut [u8]) {
        copy_in(self.req_va + RESP_AT, out);
    }
}

fn header(kind: u32) -> [u8; 24] {
    let mut h = [0u8; 24];
    h[0..4].copy_from_slice(&kind.to_le_bytes());
    h
}

fn edid_magic_ok(edid: &[u8]) -> bool {
    let magic = [0x00u8, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    edid.get(32..40) == Some(&magic[..])
}

fn run_driver(handle: u64) -> Result<(), &'static str> {
    let mut dev = VirtioPci::open(handle)?;
    dev.begin()?;
    let offered = dev.device_features();
    let mut wanted = zelqa_virtio::FEATURE_VERSION_1;
    if offered & GPU_FEATURE_EDID != 0 {
        wanted |= GPU_FEATURE_EDID;
    }
    let features = dev.negotiate(wanted)?;
    let queue = dev.setup_queue(0, 8)?;
    dev.driver_ok()?;
    let gate = dev.irq_gate();
    let (req_va, req_pa) = alloc_dma(1)?;
    let mut gpu = Gpu {
        dev,
        queue,
        gate,
        req_va,
        req_pa,
    };

    let resp_type = gpu.command(&header(0x0100), 24 + 16 * 24)?;
    if resp_type != RESP_OK_DISPLAY_INFO {
        return Err("GET_DISPLAY_INFO failed");
    }
    let mut info = [0u8; 24 + 16 * 24];
    gpu.read_resp(&mut info);
    let mut found = false;
    for mode in 0..16usize {
        let at = 24 + mode * 24;
        let w = u32_at(&info, at + 8);
        let h = u32_at(&info, at + 12);
        let enabled = u32_at(&info, at + 16);
        if enabled != 0 && w > 0 && h > 0 {
            found = true;
        }
    }
    if !found {
        return Err("virtio-gpu reports no enabled display mode");
    }
    if features & GPU_FEATURE_EDID != 0 {
        let mut req = [0u8; 32];
        req[0..4].copy_from_slice(&0x010au32.to_le_bytes());
        let resp_type = gpu.command(&req, 24 + 8 + 1024)?;
        if resp_type != RESP_OK_EDID {
            return Err("GET_EDID failed");
        }
        let mut edid = [0u8; 24 + 8 + 1024];
        gpu.read_resp(&mut edid);
        let size = u32_at(&edid, 24);
        if size < 128 || size > 1024 || !edid_magic_ok(&edid) {
            return Err("virtio-gpu returned a bad EDID");
        }
    }

    let mut create = [0u8; 40];
    create[0..4].copy_from_slice(&0x0101u32.to_le_bytes());
    create[24..28].copy_from_slice(&RESOURCE_ID.to_le_bytes());
    create[28..32].copy_from_slice(&1u32.to_le_bytes());
    create[32..36].copy_from_slice(&WIDTH.to_le_bytes());
    create[36..40].copy_from_slice(&HEIGHT.to_le_bytes());
    if gpu.command(&create, 24)? != RESP_OK_NODATA {
        return Err("RESOURCE_CREATE_2D failed");
    }
    let (backing_va, backing_pa) = alloc_dma(BACKING_PAGES)?;
    let len = WIDTH * HEIGHT * BPP;
    // Write a recognisable pattern into the backing so the flush has content.
    let mut tile = [0u8; 256];
    for (i, byte) in tile.iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(7).wrapping_add(3);
    }
    for chunk in 0..(len as usize / tile.len()) {
        copy_out(backing_va + (chunk * tile.len()) as u64, &tile);
    }
    let mut attach = [0u8; 48];
    attach[0..4].copy_from_slice(&0x0106u32.to_le_bytes());
    attach[24..28].copy_from_slice(&RESOURCE_ID.to_le_bytes());
    attach[28..32].copy_from_slice(&1u32.to_le_bytes());
    attach[32..40].copy_from_slice(&backing_pa.to_le_bytes());
    attach[40..44].copy_from_slice(&len.to_le_bytes());
    if gpu.command(&attach, 24)? != RESP_OK_NODATA {
        return Err("RESOURCE_ATTACH_BACKING failed");
    }
    let mut flush = [0u8; 48];
    flush[0..4].copy_from_slice(&0x0104u32.to_le_bytes());
    flush[32..36].copy_from_slice(&WIDTH.to_le_bytes());
    flush[36..40].copy_from_slice(&HEIGHT.to_le_bytes());
    flush[40..44].copy_from_slice(&RESOURCE_ID.to_le_bytes());
    if gpu.command(&flush, 24)? != RESP_OK_NODATA {
        return Err("RESOURCE_FLUSH failed");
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
        if info.vendor != 0x1af4 || info.device != 0x1050 {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match run_driver(handle) {
            Ok(()) => {
                zelqa_rt::say("driver-gpu-ok\n");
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
