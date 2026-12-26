// SPDX-License-Identifier: Apache-2.0
//! NVMe driver (M17 T6): controller reset, admin queue, Identify Controller
//! and Namespace, I/O completion and submission queues, and a sector write
//! followed by a read-back compare.
//!
//! The driver is a user-space service (`kind = driver`) matched to the QEMU
//! NVMe PCI function (`1b36:0010`). It maps BAR 0 with `SYS_DEV_MMIO`, uses
//! `SYS_DMA_ALLOC` for the queues and data buffer, and binds the device
//! interrupt to a Gate with `SYS_DEV_IRQ`. Completions are polled so the test
//! is deterministic.
#![no_std]
#![no_main]

const NVME_VENDOR: u16 = 0x1b36;
const NVME_DEVICE: u16 = 0x0010;

const REG_CAP: u64 = 0x00;
const REG_CC: u64 = 0x14;
const REG_CSTS: u64 = 0x1c;
const REG_AQA: u64 = 0x24;
const REG_ASQ: u64 = 0x28;
const REG_ACQ: u64 = 0x30;
const REG_INTMS: u64 = 0x0c;
const DOORBELL_BASE: u64 = 0x1000;

const ADMIN_DEPTH: usize = 32;
const IO_DEPTH: usize = 32;
const ENTRY_BYTES: u64 = 64;
const CQE_BYTES: u64 = 16;

const OP_ADMIN_CREATE_SQ: u8 = 0x01;
const OP_ADMIN_CREATE_CQ: u8 = 0x05;
const OP_ADMIN_IDENTIFY: u8 = 0x06;
const OP_IO_WRITE: u8 = 0x01;
const OP_IO_READ: u8 = 0x02;

const TEST_LBA: u64 = 2;
const SECTOR_BYTES: usize = 512;

fn rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn dma_rd8(a: u64) -> u8 {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u8) }
}

fn dma_rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn dma_wr8(a: u64, v: u8) {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u8, v) }
}

fn dma_wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn dma_wr64(a: u64, v: u64) {
    dma_wr32(a, v as u32);
    dma_wr32(a + 4, (v >> 32) as u32);
}

fn zero_page(va: u64) {
    // SAFETY: `va` is the start of a DMA page mapped writable into this Task.
    unsafe { core::ptr::write_bytes(va as *mut u8, 0, 4096) }
}

struct Dma {
    va: u64,
    pa: u64,
}

fn alloc_page() -> Result<Dma, &'static str> {
    let mut pa = 0u64;
    let va = zelqa_rt::dma_alloc(1, &mut pa);
    if va >= u64::MAX - 64 || pa == 0 || pa & 0xfff != 0 || va & 0xfff != 0 {
        return Err("DMA page allocation failed");
    }
    zero_page(va);
    Ok(Dma { va, pa })
}

fn wait_true<F: FnMut() -> bool>(mut f: F, what: &'static str) -> Result<(), &'static str> {
    let mut spins = 0u64;
    loop {
        if f() {
            return Ok(());
        }
        spins += 1;
        if spins % 1024 == 0 {
            zelqa_rt::yield_now();
        }
        if spins > 20_000_000 {
            return Err(what);
        }
    }
}

struct Queue {
    sq: Dma,
    cq: Dma,
    depth: usize,
    sq_tail: usize,
    cq_head: usize,
    cq_phase: bool,
    cid: u16,
}

impl Queue {
    fn new(depth: usize) -> Result<Self, &'static str> {
        if depth == 0 || !depth.is_power_of_two() {
            return Err("NVMe queue depth is not a power of two");
        }
        Ok(Self {
            sq: alloc_page()?,
            cq: alloc_page()?,
            depth,
            sq_tail: 0,
            cq_head: 0,
            cq_phase: true,
            cid: 1,
        })
    }

    fn next_cid(&mut self) -> u16 {
        let cid = self.cid;
        self.cid = self.cid.wrapping_add(1);
        if self.cid == 0 {
            self.cid = 1;
        }
        cid
    }

    /// Writes one 64-byte command into the submission queue and returns the
    /// tail index that must be written to the SQ tail doorbell.
    fn submit(&mut self, cmd: &[u32; 16]) -> u32 {
        let at = self.sq.va + (self.sq_tail as u64) * ENTRY_BYTES;
        for (i, word) in cmd.iter().enumerate() {
            dma_wr32(at + (i as u64) * 4, *word);
        }
        let tail = (self.sq_tail + 1) % self.depth;
        self.sq_tail = tail;
        tail as u32
    }

    /// Polls the completion queue for `cid`, advances the head and returns
    /// the new head index that must be written to the CQ head doorbell.
    fn complete(&mut self, cid: u16, what: &'static str) -> Result<u32, &'static str> {
        let mut spins = 0u64;
        loop {
            let at = self.cq.va + (self.cq_head as u64) * CQE_BYTES;
            let dw3 = dma_rd32(at + 12);
            if ((dw3 >> 16) & 1) == u32::from(self.cq_phase) {
                core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
                let dw3 = dma_rd32(at + 12);
                if ((dw3 >> 16) & 1) != u32::from(self.cq_phase) {
                    return Err("NVMe completion phase changed while reading");
                }
                let got_cid = (dw3 & 0xffff) as u16;
                let status = dw3 >> 17;
                self.cq_head = (self.cq_head + 1) % self.depth;
                if self.cq_head == 0 {
                    self.cq_phase = !self.cq_phase;
                }
                if got_cid != cid {
                    return Err("NVMe completion id does not match the command");
                }
                if status != 0 {
                    return Err(what);
                }
                return Ok(self.cq_head as u32);
            }
            spins += 1;
            if spins % 1024 == 0 {
                zelqa_rt::yield_now();
            }
            if spins > 20_000_000 {
                return Err(what);
            }
        }
    }
}

struct Controller {
    mmio: u64,
    dstride: u64,
    db: u64,
    admin: Queue,
    data: Dma,
}

fn build_cmd(cid: u16, opcode: u8, nsid: u32, prp1: u64, cdw10: u32, cdw11: u32) -> [u32; 16] {
    let mut cmd = [0u32; 16];
    cmd[0] = u32::from(opcode) | (u32::from(cid) << 16);
    cmd[1] = nsid;
    cmd[6] = prp1 as u32;
    cmd[7] = (prp1 >> 32) as u32;
    cmd[10] = cdw10;
    cmd[11] = cdw11;
    cmd
}

impl Controller {
    fn new(mmio: u64, handle: u64) -> Result<Self, &'static str> {
        if mmio == 0 || mmio >= u64::MAX - 64 || mmio & 0xfff != 0 {
            return Err("NVMe BAR 0 is not mapped");
        }
        let cap_lo = rd32(mmio + REG_CAP);
        let cap_hi = rd32(mmio + REG_CAP + 4);
        let mqes = u64::from(cap_lo & 0xffff);
        if mqes + 1 < ADMIN_DEPTH.max(IO_DEPTH) as u64 {
            return Err("NVMe queue depth is not supported");
        }
        // CAP.CSS bit 0 (CAP high bit 5) says the NVM command set is supported.
        if cap_hi & (1 << 5) == 0 {
            return Err("NVMe controller does not support the NVM command set");
        }
        let dstrd = u64::from(cap_hi & 0x0f);
        let dstride = 4u64 << dstrd;
        let db = mmio.checked_add(DOORBELL_BASE).ok_or("bad NVMe doorbell base")?;

        let gate = zelqa_rt::gate_create();
        if gate >= u64::MAX - 64 {
            return Err("could not create the NVMe IRQ gate");
        }
        if zelqa_rt::dev_irq(handle, gate) != 0 {
            return Err("could not bind the NVMe interrupt");
        }
        Ok(Self {
            mmio,
            dstride,
            db,
            admin: Queue::new(ADMIN_DEPTH)?,
            data: alloc_page()?,
        })
    }

    fn csts_ready(&self) -> bool {
        rd32(self.mmio + REG_CSTS) & 1 != 0
    }

    fn init(&mut self) -> Result<(), &'static str> {
        // Disable the controller, then program the admin queue and enable it.
        wr32(self.mmio + REG_CC, 0);
        wait_true(
            || !self.csts_ready(),
            "NVMe controller did not disable",
        )?;
        let aqa = ((ADMIN_DEPTH as u32 - 1) << 16) | (ADMIN_DEPTH as u32 - 1);
        wr32(self.mmio + REG_AQA, aqa);
        dma_wr64(self.mmio + REG_ASQ, self.admin.sq.pa);
        dma_wr64(self.mmio + REG_ACQ, self.admin.cq.pa);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        // EN=1, CSS=0 (NVM), MPS=0 (4 KiB), AMS=0, IOSQES=6, IOCQES=4.
        let cc = 1 | (6 << 16) | (4 << 20);
        wr32(self.mmio + REG_CC, cc);
        wait_true(|| self.csts_ready(), "NVMe controller did not become ready")?;
        // The IRQ gate is bound above; mask the vectors while completions are
        // polled so no gate messages accumulate during the test.
        wr32(self.mmio + REG_INTMS, 0xffff_ffff);
        Ok(())
    }

    fn admin_cmd(
        &mut self,
        opcode: u8,
        nsid: u32,
        prp1: u64,
        cdw10: u32,
        cdw11: u32,
        what: &'static str,
    ) -> Result<(), &'static str> {
        let cid = self.admin.next_cid();
        let cmd = build_cmd(cid, opcode, nsid, prp1, cdw10, cdw11);
        let tail = self.admin.submit(&cmd);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        // Doorbell 0, index 0: admin submission queue tail.
        wr32(self.db, tail);
        let head = self.admin.complete(cid, what)?;
        // Doorbell 0, index 1: admin completion queue head.
        wr32(self.db + self.dstride, head);
        Ok(())
    }
}

fn field_contains(va: u64, start: usize, len: usize, needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > len {
        return false;
    }
    for off in 0..=(len - needle.len()) {
        let mut ok = true;
        for (i, b) in needle.iter().enumerate() {
            if dma_rd8(va + (start + off + i) as u64) != *b {
                ok = false;
                break;
            }
        }
        if ok {
            return true;
        }
    }
    false
}

fn field_nonblank(va: u64, start: usize, len: usize) -> bool {
    for i in 0..len {
        let b = dma_rd8(va + (start + i) as u64);
        if b.is_ascii_graphic() {
            return true;
        }
    }
    false
}

fn pattern(i: usize) -> u8 {
    (i as u8).wrapping_mul(7).wrapping_add(0x5a)
}

fn run(handle: u64) -> Result<(), &'static str> {
    let mmio = zelqa_rt::dev_mmio(handle, 0);
    if mmio >= u64::MAX - 64 {
        return Err("could not map the NVMe BAR 0");
    }
    let mut ctl = Controller::new(mmio, handle)?;
    ctl.init()?;

    // Identify Controller: serial number (bytes 4..24) and model (24..64).
    zero_page(ctl.data.va);
    ctl.admin_cmd(
        OP_ADMIN_IDENTIFY,
        0,
        ctl.data.pa,
        1, // CNS = 1: Identify Controller
        0,
        "NVMe Identify Controller failed",
    )?;
    if !field_nonblank(ctl.data.va, 24, 40) {
        return Err("NVMe Identify Controller returned no model string");
    }
    if !field_contains(ctl.data.va, 4, 20, b"ZELQA01") {
        return Err("NVMe Identify Controller serial does not match the device");
    }

    // Identify Namespace 1: size and LBA format.
    zero_page(ctl.data.va);
    ctl.admin_cmd(
        OP_ADMIN_IDENTIFY,
        1,
        ctl.data.pa,
        0, // CNS = 0: Identify Namespace
        0,
        "NVMe Identify Namespace failed",
    )?;
    let nsze = u64::from_le_bytes([
        dma_rd8(ctl.data.va),
        dma_rd8(ctl.data.va + 1),
        dma_rd8(ctl.data.va + 2),
        dma_rd8(ctl.data.va + 3),
        dma_rd8(ctl.data.va + 4),
        dma_rd8(ctl.data.va + 5),
        dma_rd8(ctl.data.va + 6),
        dma_rd8(ctl.data.va + 7),
    ]);
    if nsze < 16 {
        return Err("NVMe namespace is too small");
    }
    let lbads = dma_rd8(ctl.data.va + 128 + 2);
    if lbads != 9 {
        return Err("NVMe namespace LBA size is not 512 bytes");
    }

    // Create I/O completion queue 1, then submission queue 1.
    zero_page(ctl.data.va);
    let io_cq = alloc_page()?;
    let io_sq = alloc_page()?;
    let depth_bits = (IO_DEPTH as u32 - 1) << 16;
    ctl.admin_cmd(
        OP_ADMIN_CREATE_CQ,
        0,
        io_cq.pa,
        depth_bits | 1,
        1, // PC = 1: physically contiguous
        "NVMe Create I/O Completion Queue failed",
    )?;
    ctl.admin_cmd(
        OP_ADMIN_CREATE_SQ,
        0,
        io_sq.pa,
        depth_bits | 1,
        (1 << 16) | 1, // CQID = 1, PC = 1
        "NVMe Create I/O Submission Queue failed",
    )?;

    let mut io = Queue {
        sq: io_sq,
        cq: io_cq,
        depth: IO_DEPTH,
        sq_tail: 0,
        cq_head: 0,
        cq_phase: true,
        cid: 1,
    };
    let confirm_cid = |q: &mut Queue| -> u16 { q.next_cid() };
    let sq_db = |c: &Controller| c.db + 2 * c.dstride;
    let cq_db = |c: &Controller| c.db + 3 * c.dstride;

    // Write a pattern to one sector, then read it back and compare.
    for i in 0..SECTOR_BYTES {
        dma_wr8(ctl.data.va + i as u64, pattern(i));
    }
    let cid = confirm_cid(&mut io);
    let cmd = build_cmd(
        cid,
        OP_IO_WRITE,
        1,
        ctl.data.pa,
        TEST_LBA as u32,
        (TEST_LBA >> 32) as u32,
    );
    let tail = io.submit(&cmd);
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    wr32(sq_db(&ctl), tail);
    let head = io.complete(cid, "NVMe sector write failed")?;
    wr32(cq_db(&ctl), head);

    for i in 0..SECTOR_BYTES {
        dma_wr8(ctl.data.va + i as u64, 0);
    }
    let cid = confirm_cid(&mut io);
    let mut cmd = build_cmd(
        cid,
        OP_IO_READ,
        1,
        ctl.data.pa,
        TEST_LBA as u32,
        (TEST_LBA >> 32) as u32,
    );
    cmd[12] = 0; // NLB = 1 block
    let tail = io.submit(&cmd);
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    wr32(sq_db(&ctl), tail);
    let head = io.complete(cid, "NVMe sector read failed")?;
    wr32(cq_db(&ctl), head);

    for i in 0..SECTOR_BYTES {
        if dma_rd8(ctl.data.va + i as u64) != pattern(i) {
            return Err("NVMe read-back data mismatch");
        }
    }
    zelqa_rt::say("nvme-ok\n");
    loop {
        zelqa_rt::yield_now();
    }
}

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"nvme-bad: ";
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
            report_bad("no NVMe device found");
        }
        if rc != 0 {
            report_bad("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != NVME_VENDOR || info.device != NVME_DEVICE {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            report_bad("could not open the NVMe device");
        }
        // Reset first, as a driver does with a card that is stuck: it must work after.
        if !zelqa_rt::dev_reset(handle, zelqa_rt::gate_create()) {
            report_bad("could not reset the NVMe device");
        }
        match run(handle) {
            Ok(()) => loop {
                zelqa_rt::yield_now();
            },
            Err(why) => {
                zelqa_rt::close(handle);
                report_bad(why);
            }
        }
    }
}
