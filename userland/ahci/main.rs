// SPDX-License-Identifier: Apache-2.0
//! AHCI driver (M17 T7): HBA reset, port selection and reset, command list,
//! received FIS area, command table and PRDT, an IDENTIFY DEVICE check, and a
//! WRITE DMA EXT followed by a READ DMA EXT sector compare.
//!
//! The driver is a user-space service (`kind = driver`) matched to the QEMU
//! ich9-ahci PCI function (`8086:2922`). It maps BAR 5 (ABAR) with
//! `SYS_DEV_MMIO`, uses `SYS_DMA_ALLOC` for the command list/FIS/table page and
//! the data page, and binds the device interrupt to a Gate with `SYS_DEV_IRQ`.
//! Completions are polled so the test is deterministic.
#![no_std]
#![no_main]

const AHCI_VENDOR: u16 = 0x8086;
const AHCI_DEVICE: u16 = 0x2922;
const ABAR_BAR: u64 = 5;

const REG_CAP: u64 = 0x00;
const REG_GHC: u64 = 0x04;
const REG_PI: u64 = 0x0c;
const PORT_BASE: u64 = 0x100;
const PORT_STRIDE: u64 = 0x80;

const PX_CLB: u64 = 0x00;
const PX_CLBU: u64 = 0x04;
const PX_FB: u64 = 0x08;
const PX_FBU: u64 = 0x0c;
const PX_IS: u64 = 0x10;
const PX_CMD: u64 = 0x18;
const PX_TFD: u64 = 0x20;
const PX_SSTS: u64 = 0x28;
const PX_SCTL: u64 = 0x2c;
const PX_SERR: u64 = 0x30;
const PX_CI: u64 = 0x38;

const GHC_HR: u32 = 1 << 0;
const GHC_AE: u32 = 1 << 31;
const CMD_ST: u32 = 1 << 0;
const CMD_FRE: u32 = 1 << 4;
const CMD_FR: u32 = 1 << 14;
const CMD_CR: u32 = 1 << 15;
const TFD_ERR: u32 = 1 << 0;
const TFD_DF: u32 = 1 << 5;
const TFD_BSY: u32 = 1 << 7;
const TFD_DRQ: u32 = 1 << 3;
const IS_TFES: u32 = 1 << 30;

const CMD_IDENTIFY: u8 = 0xec;
const CMD_READ_DMA_EXT: u8 = 0x25;
const CMD_WRITE_DMA_EXT: u8 = 0x35;

const CL_FIS_OFF: u64 = 0x400;
const CL_TABLE_OFF: u64 = 0x500;

const TEST_LBA: u64 = 2;
const SECTOR_BYTES: usize = 512;

fn rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped ABAR window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped ABAR window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn dma_rd8(a: u64) -> u8 {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u8) }
}

fn dma_wr8(a: u64, v: u8) {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u8, v) }
}

fn dma_wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn zero_bytes(va: u64, len: usize) {
    // SAFETY: `va..va+len` is inside a DMA page mapped writable into this Task.
    unsafe { core::ptr::write_bytes(va as *mut u8, 0, len) }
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
    zero_bytes(va, 4096);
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

struct Port {
    regs: u64,
}

impl Port {
    fn new(abar: u64, index: u32) -> Self {
        Self {
            regs: abar + PORT_BASE + u64::from(index) * PORT_STRIDE,
        }
    }

    fn read32(&self, off: u64) -> u32 {
        rd32(self.regs + off)
    }

    fn write32(&self, off: u64, v: u32) {
        wr32(self.regs + off, v);
    }

    fn det(&self) -> u32 {
        self.read32(PX_SSTS) & 0x0f
    }

    fn clear_status(&self) {
        self.write32(PX_IS, 0xffff_ffff);
        self.write32(PX_SERR, 0xffff_ffff);
    }

    /// Stops the command engine, sets up the command list and FIS receive
    /// page, and starts the engine again.
    fn start(&self, page: &Dma) -> Result<(), &'static str> {
        let cmd = self.read32(PX_CMD);
        self.write32(PX_CMD, cmd & !CMD_ST);
        wait_true(|| self.read32(PX_CMD) & CMD_CR == 0, "AHCI port did not stop")?;
        let cmd = self.read32(PX_CMD);
        if cmd & CMD_FRE != 0 {
            self.write32(PX_CMD, cmd & !CMD_FRE);
            wait_true(
                || self.read32(PX_CMD) & CMD_FR == 0,
                "AHCI FIS receive did not stop",
            )?;
        }

        // Program the command list and received FIS bases while the engine is stopped.
        self.write32(PX_CLB, page.pa as u32);
        self.write32(PX_CLBU, (page.pa >> 32) as u32);
        self.write32(PX_FB, (page.pa + CL_FIS_OFF) as u32);
        self.write32(PX_FBU, ((page.pa + CL_FIS_OFF) >> 32) as u32);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);

        self.clear_status();
        let cmd = self.read32(PX_CMD);
        self.write32(PX_CMD, cmd | CMD_FRE);
        wait_true(
            || self.read32(PX_CMD) & CMD_FR != 0,
            "AHCI FIS receive did not start",
        )?;
        let cmd = self.read32(PX_CMD);
        self.write32(PX_CMD, cmd | CMD_ST);
        wait_true(
            || self.read32(PX_CMD) & CMD_CR != 0,
            "AHCI command engine did not start",
        )?;
        wait_true(
            || self.read32(PX_TFD) & (TFD_BSY | TFD_DRQ) == 0,
            "AHCI port is not idle",
        )?;
        Ok(())
    }
}

struct Hba {
    port: Port,
    cl: Dma,
    data: Dma,
}

impl Hba {
    fn new(port: Port, cl: Dma, data: Dma) -> Self {
        Self { port, cl, data }
    }

    /// Issues one command in command slot 0 with one PRDT entry covering
    /// `self.data`. Returns when the port clears the issued bit and reports
    /// no task-file error.
    fn command(
        &mut self,
        fis_cmd: u8,
        lba: u64,
        count: u16,
        write: bool,
        what: &'static str,
    ) -> Result<(), &'static str> {
        let hdr = self.cl.va;
        let ct = self.cl.va + CL_TABLE_OFF;
        let ct_pa = self.cl.pa + CL_TABLE_OFF;
        zero_bytes(hdr, 32);
        zero_bytes(ct, 0x90);

        // Command header: CFL = 5 dwords (H2D register FIS), PRDTL = 1.
        let mut dw0 = 5u32 | (1 << 16);
        if write {
            dw0 |= 1 << 6;
        }
        dma_wr32(hdr, dw0);
        dma_wr32(hdr + 8, ct_pa as u32);
        dma_wr32(hdr + 12, (ct_pa >> 32) as u32);

        // Host-to-device register FIS.
        dma_wr8(ct, 0x27);
        dma_wr8(ct + 1, 0x80); // C = 1
        dma_wr8(ct + 2, fis_cmd);
        dma_wr8(ct + 4, (lba & 0xff) as u8);
        dma_wr8(ct + 5, ((lba >> 8) & 0xff) as u8);
        dma_wr8(ct + 6, ((lba >> 16) & 0xff) as u8);
        dma_wr8(ct + 7, 0x40); // device: LBA mode
        dma_wr8(ct + 8, ((lba >> 24) & 0xff) as u8);
        dma_wr8(ct + 9, ((lba >> 32) & 0xff) as u8);
        dma_wr8(ct + 10, ((lba >> 40) & 0xff) as u8);
        dma_wr8(ct + 12, (count & 0xff) as u8);
        dma_wr8(ct + 13, (count >> 8) as u8);

        // One PRDT entry: data buffer, byte count - 1.
        let prdt = ct + 0x80;
        dma_wr32(prdt, self.data.pa as u32);
        dma_wr32(prdt + 4, (self.data.pa >> 32) as u32);
        dma_wr32(prdt + 8, 0);
        dma_wr32(prdt + 12, (SECTOR_BYTES as u32 - 1) & 0x00ff_ffff);

        self.port.clear_status();
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.port.write32(PX_CI, 1);
        wait_true(
            || self.port.read32(PX_CI) & 1 == 0,
            what,
        )?;
        let is = self.port.read32(PX_IS);
        if is & IS_TFES != 0 {
            return Err(what);
        }
        let tfd = self.port.read32(PX_TFD);
        if tfd & (TFD_ERR | TFD_DF) != 0 {
            return Err(what);
        }
        Ok(())
    }
}

fn controller_has_disk(abar: u64) -> Result<Option<(u64, u32)>, &'static str> {
    let cap = rd32(abar + REG_CAP);
    let np = cap & 0x1f;
    let pi = rd32(abar + REG_PI);
    for port in 0..=np {
        if pi & (1 << port) == 0 {
            continue;
        }
        let p = Port::new(abar, port);
        if p.det() == 3 {
            return Ok(Some((abar, port)));
        }
    }
    Ok(None)
}

/// IDENTIFY DEVICE strings are stored with each 16-bit word byte-swapped.
fn ata_string_matches(va: u64, start: usize, needle: &[u8]) -> bool {
    for (i, want) in needle.iter().enumerate() {
        let off = start + (i & !1) + ((i & 1) ^ 1);
        if dma_rd8(va + off as u64) != *want {
            return false;
        }
    }
    true
}

fn pattern(i: usize) -> u8 {
    (i as u8).wrapping_mul(7).wrapping_add(0x5a)
}

fn run(hba: &mut Hba) -> Result<(), &'static str> {
    // Identify the device and check the serial number programmed into QEMU.
    zero_bytes(hba.data.va, SECTOR_BYTES);
    hba.command(CMD_IDENTIFY, 0, 0, false, "AHCI IDENTIFY failed")?;
    if !ata_string_matches(hba.data.va, 20, b"ZELQAHD") {
        return Err("AHCI IDENTIFY serial does not match the device");
    }

    // Write a pattern to one sector, then read it back and compare.
    for i in 0..SECTOR_BYTES {
        dma_wr8(hba.data.va + i as u64, pattern(i));
    }
    hba.command(
        CMD_WRITE_DMA_EXT,
        TEST_LBA,
        1,
        true,
        "AHCI sector write failed",
    )?;

    zero_bytes(hba.data.va, SECTOR_BYTES);
    hba.command(
        CMD_READ_DMA_EXT,
        TEST_LBA,
        1,
        false,
        "AHCI sector read failed",
    )?;
    for i in 0..SECTOR_BYTES {
        if dma_rd8(hba.data.va + i as u64) != pattern(i) {
            return Err("AHCI read-back data mismatch");
        }
    }
    zelqa_rt::say("ahci-ok\n");
    loop {
        zelqa_rt::yield_now();
    }
}

fn try_device(handle: u64) -> Result<(), &'static str> {
    let abar = zelqa_rt::dev_mmio(handle, ABAR_BAR);
    if abar >= u64::MAX - 64 {
        return Err("could not map the AHCI BAR 5");
    }

    // Reset the HBA: stop, enable AHCI mode, then soft-reset.
    let ghc = rd32(abar + REG_GHC);
    wr32(abar + REG_GHC, ghc | GHC_AE);
    wr32(abar + REG_GHC, rd32(abar + REG_GHC) | GHC_HR);
    wait_true(
        || rd32(abar + REG_GHC) & GHC_HR == 0,
        "AHCI HBA reset did not finish",
    )?;
    wr32(abar + REG_GHC, rd32(abar + REG_GHC) | GHC_AE);

    // QEMU leaves PxSIG at 0xffffffff after an HBA reset, so select the port
    // by link state and let IDENTIFY DEVICE confirm the disk identity.
    let Some((abar, port_index)) = controller_has_disk(abar)? else {
        return Err(NO_DISK);
    };

    let gate = zelqa_rt::gate_create();
    if gate >= u64::MAX - 64 {
        return Err("could not create the AHCI IRQ gate");
    }
    if zelqa_rt::dev_irq(handle, gate) != 0 {
        return Err("could not bind the AHCI interrupt");
    }

    // Reset the selected port and wait for the link.
    let port = Port::new(abar, port_index);
    let sctl = port.read32(PX_SCTL);
    port.write32(PX_SCTL, (sctl & !0x0f) | 1);
    wait_true(|| port.det() == 0 || port.det() == 3, "AHCI port reset timed out")?;
    port.write32(PX_SCTL, sctl & !0x0f);
    wait_true(|| port.det() == 3, "AHCI link did not come up")?;

    let cl = alloc_page()?;
    let data = alloc_page()?;
    port.start(&cl)?;

    let mut hba = Hba::new(port, cl, data);
    run(&mut hba)
}

const NO_DISK: &str = "AHCI controller has no SATA disk on any port";

/// A controller with nothing on it is no fault: many machines have one.
fn rest() -> ! {
    zelqa_rt::say("ahci: no disk\n");
    let gate = zelqa_rt::gate_create();
    loop {
        let mut message = [0u8; 16];
        let _ = zelqa_rt::recv(gate, &mut message);
    }
}

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"ahci-bad: ";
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
    let mut last = "no AHCI device found";
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        let rc = zelqa_rt::dev_list(index, &mut info);
        if rc == zelqa_rt::ERR_NOT_FOUND {
            if last == NO_DISK {
                rest();
            }
            report_bad(last);
        }
        if rc != 0 {
            report_bad("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != AHCI_VENDOR || info.device != AHCI_DEVICE {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match try_device(handle) {
            Ok(()) => loop {
                zelqa_rt::yield_now();
            },
            Err(why) => {
                zelqa_rt::close(handle);
                last = why;
            }
        }
    }
}
