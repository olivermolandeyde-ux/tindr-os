// SPDX-License-Identifier: Apache-2.0
//! GICv2 / GICv3 and the ARM generic timer (1 kHz virtual or EL1 physical PPI).

use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use zelqa_acpi::{Acpi, MadtEntry, PhysMem};
use zelqa_bootinfo::BootInfo;
use zelqa_fdt::{ArmTimer, Fdt, GicKind, InterruptController};

const GICD_CTLR: u32 = 0x000;
const GICD_ISENABLER: u32 = 0x100;
const GICD_IPRIORITY: u32 = 0x400;
const GICD_ICFGR: u32 = 0xC00;
const GICD_IROUTER: u32 = 0x6000;
const GICD_IGROUP: u32 = 0x080;
const GICD_CTLR_ENABLE: u32 = 1;
const GICD_CTLR_ARE_NS: u32 = 1 << 4;
const GICD_CTLR_ENABLE_G1NS: u32 = 1 << 1;

const GICC_CTLR: u32 = 0x0000;
const GICC_PMR: u32 = 0x0004;
const GICC_BPR: u32 = 0x0008;
const GICC_IAR: u32 = 0x000C;
const GICC_EOIR: u32 = 0x0010;
const GICC_CTLR_ENABLE: u32 = 1;

const GICR_WAKER: u32 = 0x0014;
const GICR_SGI_BASE: u32 = 0x1_0000;
const GICR_IGROUPR0: u32 = GICR_SGI_BASE + 0x0080;
const GICR_ISENABLER0: u32 = GICR_SGI_BASE + 0x0100;
const GICR_IPRIORITY: u32 = GICR_SGI_BASE + 0x0400;
const GICR_ICFGR1: u32 = GICR_SGI_BASE + 0x0C04;
const GICR_WAKER_SLEEP: u32 = 1 << 1;
const GICR_WAKER_CHILDREN: u32 = 1 << 2;

const SPURIOUS: u32 = 1023;

static GICD_BASE: AtomicU64 = AtomicU64::new(0);
static GICC_BASE: AtomicU64 = AtomicU64::new(0);
static GICR_BASE: AtomicU64 = AtomicU64::new(0);
static GIC_VERSION: AtomicU32 = AtomicU32::new(0);
static TIMER_GSIV: AtomicU32 = AtomicU32::new(0);
static TIMER_PERIOD: AtomicU64 = AtomicU64::new(0);
static TIMER_FREQ: AtomicU64 = AtomicU64::new(0);
static LAST_CVAL: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];

#[derive(Debug, Clone, Copy)]
pub struct Setup {
    pub kind: GicKind,
    pub gicd: u64,
    pub cpu_or_redist: u64,
    pub timer_gsiv: u32,
    pub freq: u64,
    pub from_dt: bool,
}

fn mmio_u32(base: u64, off: u32) -> *mut u32 {
    crate::paging::kpa(base + u64::from(off)) as *mut u32
}

fn read32(base: u64, off: u32) -> u32 {
    // SAFETY: `base` is a GIC register block we mapped as device memory.
    unsafe { core::ptr::read_volatile(mmio_u32(base, off)) }
}

fn write32(base: u64, off: u32, value: u32) {
    // SAFETY: same as `read32`.
    unsafe { core::ptr::write_volatile(mmio_u32(base, off), value) };
}

fn from_madt<M: PhysMem>(acpi: &Acpi<'_, M>) -> Option<(GicKind, u64, u64)> {
    let madt = acpi.madt()?;
    let mut gicd = None;
    let mut version = 0u8;
    let mut gicc = None;
    let mut gicr = None;
    for e in madt.entries() {
        match e {
            MadtEntry::Gicd {
                base, version: v, ..
            } if base != 0 => {
                gicd = Some(base);
                version = v;
            }
            MadtEntry::Gicc {
                base,
                gicr: r,
                flags,
                ..
            } if e.enabled() => {
                if base != 0 {
                    gicc = Some(base);
                }
                if r != 0 {
                    gicr = Some(r);
                }
                let _ = flags;
            }
            MadtEntry::Gicr { base, .. } if gicr.is_none() && base != 0 => gicr = Some(base),
            _ => {}
        }
    }
    let gicd = gicd?;
    let kind = if version >= 3 || (gicc.is_none() && gicr.is_some()) {
        GicKind::V3
    } else {
        GicKind::V2
    };
    let second = if kind == GicKind::V3 {
        gicr.or(gicc)?
    } else {
        gicc.or(gicr)?
    };
    Some((kind, gicd, second))
}

fn from_dt(bi: &BootInfo, mem: &crate::phys::Identity<'_>) -> Option<(GicKind, u64, u64, bool)> {
    use zelqa_acpi::PhysMem as _;
    if bi.device_tree == 0 {
        return None;
    }
    let size = zelqa_fdt::total_size(mem.read(bi.device_tree, 40)?)?;
    let fdt = Fdt::new(mem.read(bi.device_tree, size)?).ok()?;
    let ic: InterruptController = fdt.interrupt_controller().ok()??;
    let second = ic.cpu_or_redist.map(|(b, _)| b)?;
    Some((ic.kind, ic.gicd, second, true))
}

fn timer_from_gtdt<M: PhysMem>(acpi: &Acpi<'_, M>) -> Option<u32> {
    let g = acpi.gtdt()?;
    if g.virtual_timer.implemented() {
        return Some(g.virtual_timer.gsiv);
    }
    if g.non_secure_el1.implemented() {
        return Some(g.non_secure_el1.gsiv);
    }
    None
}

fn timer_from_dt(bi: &BootInfo, mem: &crate::phys::Identity<'_>) -> Option<(u32, Option<u32>)> {
    use zelqa_acpi::PhysMem as _;
    if bi.device_tree == 0 {
        return None;
    }
    let size = zelqa_fdt::total_size(mem.read(bi.device_tree, 40)?)?;
    let fdt = Fdt::new(mem.read(bi.device_tree, size)?).ok()?;
    let t: ArmTimer = fdt.arm_timer().ok()??;
    let gsiv = t.virtual_timer.or(t.non_secure_el1)?;
    Some((gsiv, t.clock_frequency))
}

fn enable_ppi_v2(gicd: u64, gicc: u64, gsiv: u32) {
    let id = gsiv;
    let bit = 1u32 << (id % 32);
    let word = id / 32;
    // Group 0, highest-but-not-zero priority, enable the distributor and CPU interface.
    write32(
        gicd,
        GICD_IGROUP + word * 4,
        read32(gicd, GICD_IGROUP + word * 4) & !bit,
    );
    let pri_off = GICD_IPRIORITY + (id & !3);
    write32(
        gicd,
        pri_off,
        (read32(gicd, pri_off) & !(0xFF << ((id % 4) * 8))) | (0x80 << ((id % 4) * 8)),
    );
    // Level-triggered (clear the 2-bit field).
    let cfg_off = GICD_ICFGR + (id / 16) * 4;
    let shift = (id % 16) * 2;
    write32(gicd, cfg_off, read32(gicd, cfg_off) & !(0b11 << shift));
    write32(gicd, GICD_ISENABLER + word * 4, bit);
    write32(gicd, GICD_CTLR, GICD_CTLR_ENABLE);
    write32(gicc, GICC_PMR, 0xFF);
    write32(gicc, GICC_BPR, 0);
    write32(gicc, GICC_CTLR, GICC_CTLR_ENABLE);
}

fn gicr_for_cpu(redist: u64, cpu: usize) -> u64 {
    // QEMU virt puts CPU 0 first in the redistributor region (128 KiB per CPU).
    redist + cpu as u64 * 0x2_0000
}

fn msr_sys(op: &'static str, value: u64) {
    let _ = op;
    // SAFETY: writing an architected ICC / timer system register at the current EL.
    unsafe {
        match op {
            "icc_sre" => asm!("msr icc_sre_el1, {}", in(reg) value, options(nomem, nostack)),
            "icc_pmr" => asm!("msr icc_pmr_el1, {}", in(reg) value, options(nomem, nostack)),
            "icc_bpr1" => asm!("msr icc_bpr1_el1, {}", in(reg) value, options(nomem, nostack)),
            "icc_igrpen1" => {
                asm!("msr icc_igrpen1_el1, {}", in(reg) value, options(nomem, nostack))
            }
            "icc_ctlr" => asm!("msr icc_ctlr_el1, {}", in(reg) value, options(nomem, nostack)),
            "icc_eoir1" => asm!("msr icc_eoir1_el1, {}", in(reg) value, options(nomem, nostack)),
            _ => {}
        }
    }
}

fn mrs_sys(op: &'static str) -> u64 {
    let v: u64;
    // SAFETY: reading an architected ICC / timer system register.
    unsafe {
        match op {
            "icc_iar1" => asm!("mrs {}, icc_iar1_el1", out(reg) v, options(nomem, nostack)),
            "icc_sre" => asm!("mrs {}, icc_sre_el1", out(reg) v, options(nomem, nostack)),
            _ => v = 0,
        }
    }
    v
}

fn enable_sre() {
    let el = super::mmu::current_el();
    if el >= 2 {
        let mut sre: u64;
        // SAFETY: ICC_SRE_EL2 exists at EL2.
        unsafe {
            asm!("mrs {}, icc_sre_el2", out(reg) sre, options(nomem, nostack));
            sre |= 0b111; // Enable, DIB, SRE (and let EL1 have SRE)
            asm!("msr icc_sre_el2, {}", "isb", in(reg) sre, options(nomem, nostack));
        }
    }
    let mut sre = mrs_sys("icc_sre");
    sre |= 1; // SRE
    msr_sys("icc_sre", sre);
    // SAFETY: make the SRE write visible before the rest of the CPU interface.
    unsafe { asm!("isb", options(nomem, nostack)) };
}

fn enable_ppi_v3(gicd: u64, redist: u64, gsiv: u32, cpu: usize) {
    enable_sre();
    let rd = gicr_for_cpu(redist, cpu);
    // Wake the redistributor.
    write32(rd, GICR_WAKER, read32(rd, GICR_WAKER) & !GICR_WAKER_SLEEP);
    for _ in 0..100_000 {
        if read32(rd, GICR_WAKER) & GICR_WAKER_CHILDREN == 0 {
            break;
        }
        core::hint::spin_loop();
    }
    let bit = 1u32 << (gsiv % 32);
    write32(rd, GICR_IGROUPR0, read32(rd, GICR_IGROUPR0) | bit | 3);
    let pri_off = GICR_IPRIORITY + (gsiv & !3);
    write32(
        rd,
        pri_off,
        (read32(rd, pri_off) & !(0xFF << ((gsiv % 4) * 8))) | (0x80 << ((gsiv % 4) * 8)),
    );
    if gsiv >= 16 {
        let shift = (gsiv % 16) * 2;
        write32(rd, GICR_ICFGR1, read32(rd, GICR_ICFGR1) & !(0b11 << shift));
    }
    write32(rd, GICR_ISENABLER0, bit | 3);
    write32(
        gicd,
        GICD_CTLR,
        GICD_CTLR_ARE_NS | GICD_CTLR_ENABLE_G1NS | GICD_CTLR_ENABLE,
    );
    msr_sys("icc_pmr", 0xFF);
    msr_sys("icc_bpr1", 0);
    msr_sys("icc_ctlr", 0);
    msr_sys("icc_igrpen1", 1);
    // SAFETY: the ICC_* writes above must be visible before we take IRQs.
    unsafe { asm!("isb", options(nomem, nostack)) };
}

fn cntfrq() -> u64 {
    super::ticks_per_second()
}

fn write_cntv_cval(v: u64) {
    // SAFETY: programming the virtual timer, which we own.
    unsafe { asm!("msr cntv_cval_el0, {}", "isb", in(reg) v, options(nomem, nostack)) };
}

fn write_cntv_ctl(v: u64) {
    // SAFETY: same as `write_cntv_cval`.
    unsafe { asm!("msr cntv_ctl_el0, {}", "isb", in(reg) v, options(nomem, nostack)) };
}

fn write_cntp_cval(v: u64) {
    // SAFETY: programming the EL1 physical timer, which we own.
    unsafe { asm!("msr cntp_cval_el0, {}", "isb", in(reg) v, options(nomem, nostack)) };
}

fn write_cntp_ctl(v: u64) {
    // SAFETY: same as `write_cntp_cval`.
    unsafe { asm!("msr cntp_ctl_el0, {}", "isb", in(reg) v, options(nomem, nostack)) };
}

fn write_cval(gsiv: u32, v: u64) {
    if use_virtual(gsiv) {
        write_cntv_cval(v);
    } else {
        write_cntp_cval(v);
    }
}

fn write_ctl(gsiv: u32, v: u64) {
    if use_virtual(gsiv) {
        write_cntv_ctl(v);
    } else {
        write_cntp_ctl(v);
    }
}

fn use_virtual(gsiv: u32) -> bool {
    // PPI 11 (GSIV 27) is the virtual timer; PPI 14 (GSIV 30) is NS EL1 physical (DT order).
    gsiv == 27 || gsiv == 11
}

fn program_timer(freq: u64, gsiv: u32) -> Result<u64, &'static str> {
    if freq < 1000 {
        return Err("CNTFRQ is too low for a 1 kHz tick");
    }
    let period = freq / 1000;
    TIMER_PERIOD.store(period, Ordering::Release);
    TIMER_FREQ.store(freq, Ordering::Release);
    TIMER_GSIV.store(gsiv, Ordering::Release);
    // Compare-value, not TVAL: a late IRQ must not stretch the period, or the
    // tick count drifts from CNTVCT (visible under TCG).
    let cval = crate::arch::ticks().saturating_add(period);
    LAST_CVAL[0].store(cval, Ordering::Release);
    write_cval(gsiv, cval);
    write_ctl(gsiv, 1);
    Ok(period)
}

/// Advances the absolute deadline past `now` and returns how many 1 ms periods
/// expired. Every missed period is counted in one interrupt instead of firing a
/// backlog of interrupts back to back; the tick count still matches the clock
/// (D47, D88).
fn rearm() -> u64 {
    let cpu = crate::smp::current_cpu();
    let period = TIMER_PERIOD.load(Ordering::Acquire);
    let gsiv = TIMER_GSIV.load(Ordering::Acquire);
    let now = crate::arch::ticks();
    let mut next = LAST_CVAL[cpu]
        .load(Ordering::Acquire)
        .saturating_add(period);
    let mut ticks = 1u64;
    if now >= next {
        let extra = (now - next) / period + 1;
        ticks = ticks.saturating_add(extra);
        next = next.saturating_add(extra.saturating_mul(period));
    }
    LAST_CVAL[cpu].store(next, Ordering::Release);
    write_cval(gsiv, next);
    ticks
}

/// Enables the GIC CPU interface on an application CPU. The timer interrupt
/// stays off until [`start_ap_timer`] programs this CPU's generic timer.
pub fn init_ap(cpu: usize) -> Result<(), &'static str> {
    let version = GIC_VERSION.load(Ordering::Acquire);
    let gicd = GICD_BASE.load(Ordering::Acquire);
    if version == 0 || gicd == 0 {
        return Err("GIC is not initialised");
    }
    let gsiv = TIMER_GSIV.load(Ordering::Acquire);
    if TIMER_PERIOD.load(Ordering::Acquire) == 0 || gsiv == 0 {
        return Err("generic timer is not programmed");
    }
    if version >= 3 {
        let redist = GICR_BASE.load(Ordering::Acquire);
        enable_ppi_v3(gicd, redist, gsiv, cpu);
    } else {
        let gicc = GICC_BASE.load(Ordering::Acquire);
        if gicc == 0 {
            return Err("GICv2 CPU interface is not initialised");
        }
        // PPI enable and priority registers are banked per CPU on GICv2: each
        // CPU must enable its own timer PPI, SGI 0 (reschedule) and SGI 1 (TLB).
        enable_ppi_v2(gicd, gicc, gsiv);
        write32(gicd, GICD_ISENABLER, 3);
    }
    Ok(())
}

/// Enables the 1 kHz generic timer on an application CPU. Called from the AP
/// idle loop once an SMP test needs per-CPU ticks.
pub fn start_ap_timer(cpu: usize) -> Result<(), &'static str> {
    let period = TIMER_PERIOD.load(Ordering::Acquire);
    let gsiv = TIMER_GSIV.load(Ordering::Acquire);
    if period == 0 || gsiv == 0 {
        return Err("generic timer is not programmed");
    }
    let cval = crate::arch::ticks().saturating_add(period);
    LAST_CVAL[cpu].store(cval, Ordering::Release);
    write_cval(gsiv, cval);
    write_ctl(gsiv, 1);
    crate::time::set_timer_mode(cpu, crate::time::TIMER_PERIODIC);
    Ok(())
}

/// Stops the periodic tick on this CPU (M16 T2 tickless idle).
pub fn timer_stop() {
    let gsiv = TIMER_GSIV.load(Ordering::Acquire);
    if gsiv != 0 {
        write_ctl(gsiv, 0);
    }
}

/// Arms one one-shot generic timer interrupt after `delta_ns` nanoseconds.
pub fn timer_arm_deadline(delta_ns: u64) {
    let gsiv = TIMER_GSIV.load(Ordering::Acquire);
    let freq = TIMER_FREQ.load(Ordering::Acquire);
    if gsiv == 0 || freq == 0 {
        return;
    }
    let ticks = (delta_ns.saturating_mul(freq) / 1_000_000_000).max(1);
    let cval = crate::arch::ticks().saturating_add(ticks);
    write_cval(gsiv, cval);
    write_ctl(gsiv, 1);
}

/// Restarts the periodic 1 kHz tick on this CPU after a stop or a one-shot.
pub fn timer_resume_periodic() {
    let gsiv = TIMER_GSIV.load(Ordering::Acquire);
    let period = TIMER_PERIOD.load(Ordering::Acquire);
    if gsiv == 0 || period == 0 {
        return;
    }
    let cpu = crate::smp::current_cpu();
    let cval = crate::arch::ticks().saturating_add(period);
    LAST_CVAL[cpu].store(cval, Ordering::Release);
    write_cval(gsiv, cval);
    write_ctl(gsiv, 1);
}

/// Sends SGI `id` to one CPU.
pub fn send_ipi(cpu: usize, id: u8) {
    let version = GIC_VERSION.load(Ordering::Acquire);
    if version >= 3 {
        // ICC_SGI1R_EL1: target list in bits 0..16, Aff1 in 16..24, the SGI in 24..28
        // (not the layout of GICv2's GICD_SGIR below).
        let val = (1u64 << (cpu % 16)) | (((cpu / 16) as u64) << 16) | (u64::from(id & 0xF) << 24);
        // SAFETY: writing ICC_SGI1R_EL1 generates an SGI to the target CPU.
        unsafe {
            asm!("msr icc_sgi1r_el1, {}", in(reg) val, options(nomem, nostack));
            asm!("isb", options(nomem, nostack));
        }
    } else {
        let gicd = GICD_BASE.load(Ordering::Acquire);
        if gicd == 0 {
            return;
        }
        let val = (1u32 << (16 + cpu)) | u32::from(id & 0xF);
        write32(gicd, 0xF00, val);
    }
}

/// Identifies the GIC and generic timer from ACPI or the device tree, enables the
/// controller, and programmes a 1 kHz tick. IRQs stay masked until the caller unmasks them.
pub fn init<M: PhysMem>(
    bi: &BootInfo,
    acpi: Option<&Acpi<'_, M>>,
    mem: &crate::phys::Identity<'_>,
) -> Result<Setup, &'static str> {
    let mut used_dt = false;
    let (kind, gicd, second) = if let Some(a) = acpi
        && let Some(t) = from_madt(a)
    {
        t
    } else if let Some((k, d, s, dt)) = from_dt(bi, mem) {
        used_dt = dt;
        (k, d, s)
    } else {
        return Err("no GIC in the MADT or the device tree");
    };
    crate::paging::map_mmio(gicd, 0x1_0000)?;
    crate::paging::map_mmio(
        second,
        if kind == GicKind::V3 {
            0x2_0000 * crate::smp::MAX_CPUS as u64
        } else {
            0x2000
        },
    )?;
    GICD_BASE.store(gicd, Ordering::Release);

    let (gsiv, freq_override) = if let Some(a) = acpi
        && let Some(g) = timer_from_gtdt(a)
    {
        (g, None)
    } else if let Some((g, f)) = timer_from_dt(bi, mem) {
        used_dt = true;
        (g, f)
    } else {
        return Err("no generic timer in the GTDT or the device tree");
    };
    let freq = freq_override
        .map(u64::from)
        .filter(|&f| f >= 1000)
        .unwrap_or_else(cntfrq);

    match kind {
        GicKind::V2 => {
            GICC_BASE.store(second, Ordering::Release);
            GIC_VERSION.store(2, Ordering::Release);
            enable_ppi_v2(gicd, second, gsiv);
            // SGI 0 (IPI) and SGI 1 (TLB shootdown) for every CPU; the
            // distributor is shared.
            write32(
                gicd,
                GICD_IPRIORITY,
                (read32(gicd, GICD_IPRIORITY) & !0xFF) | 0x80,
            );
            write32(gicd, GICD_ISENABLER, 3);
        }
        GicKind::V3 => {
            GICR_BASE.store(second, Ordering::Release);
            GIC_VERSION.store(3, Ordering::Release);
            enable_ppi_v3(gicd, second, gsiv, 0);
        }
    }
    program_timer(freq, gsiv)?;
    crate::time::set_timer_mode(0, crate::time::TIMER_PERIODIC);
    Ok(Setup {
        kind,
        gicd,
        cpu_or_redist: second,
        timer_gsiv: gsiv,
        freq,
        from_dt: used_dt,
    })
}

fn ack() -> u32 {
    if GIC_VERSION.load(Ordering::Acquire) >= 3 {
        mrs_sys("icc_iar1") as u32
    } else {
        let base = GICC_BASE.load(Ordering::Acquire);
        if base == 0 {
            return SPURIOUS;
        }
        read32(base, GICC_IAR)
    }
}

fn eoi(iar: u32) {
    if GIC_VERSION.load(Ordering::Acquire) >= 3 {
        msr_sys("icc_eoir1", u64::from(iar));
    } else {
        let base = GICC_BASE.load(Ordering::Acquire);
        if base != 0 {
            write32(base, GICC_EOIR, iar);
        }
    }
}

/// Enables one shared peripheral interrupt (SPI) from the ACPI GSI numbers
/// used for PCI INTx. QEMU and ACPI boards use GSI == GIC INTID, so `gsi` is
/// the INTID. Level triggered, routed to CPU 0.
pub fn route_pci_irq(gsi: u32) -> bool {
    let gicd = GICD_BASE.load(Ordering::Acquire);
    let version = GIC_VERSION.load(Ordering::Acquire);
    if gicd == 0 || version < 2 || !(32..1020).contains(&gsi) {
        return false;
    }
    let word = gsi / 32;
    let bit = 1u32 << (gsi % 32);
    // GICv3 uses Group 1 non-secure; GICv2 in this kernel runs the CPU
    // interface in Group 0, so the SPI must belong to Group 0 there.
    let grp = read32(gicd, GICD_IGROUP + word * 4);
    let grp = if version >= 3 { grp | bit } else { grp & !bit };
    write32(gicd, GICD_IGROUP + word * 4, grp);
    // Priority 0x80 in the byte for this INTID.
    let pri = GICD_IPRIORITY + (gsi & !3);
    let shift = (gsi % 4) * 8;
    write32(
        gicd,
        pri,
        (read32(gicd, pri) & !(0xFF << shift)) | (0x80 << shift),
    );
    // Edge-triggered: QEMU raises the line again when the device reasserts
    // it after the driver reads the ISR byte. This avoids a level storm while
    // the driver has not run yet.
    let cfg = GICD_ICFGR + ((gsi / 16) * 4);
    let cfg_shift = (gsi % 16) * 2 + 1;
    write32(gicd, cfg, read32(gicd, cfg) | (1 << cfg_shift));
    if version >= 3 {
        // Route to affinity 0 (CPU 0); IROUTER is 64-bit, upper word is zero.
        write32(gicd, GICD_IROUTER + gsi * 8 + 4, 0);
        write32(gicd, GICD_IROUTER + gsi * 8, 0);
    } else {
        // Target CPU 0 in the byte-per-INTID targets register.
        let tgt = 0x800 + (gsi & !3);
        let tshift = (gsi % 4) * 8;
        write32(
            gicd,
            tgt,
            (read32(gicd, tgt) & !(0xFF << tshift)) | (0x01 << tshift),
        );
    }
    write32(gicd, GICD_ISENABLER + word * 4, bit);
    true
}

/// Handles a GIC IRQ. Returns true when the vector was an IRQ we own (timer or spurious).
pub fn handle_irq() -> bool {
    let iar = ack();
    let id = iar & 0x3FF;
    if id == SPURIOUS {
        return true;
    }
    if id == TIMER_GSIV.load(Ordering::Acquire) {
        crate::time::note_timer_irq();
        let cpu = crate::smp::current_cpu();
        match crate::time::timer_mode(cpu) {
            crate::time::TIMER_PERIODIC => {
                let ticks = rearm();
                crate::time::on_ticks(ticks);
            }
            crate::time::TIMER_DEADLINE => {
                // The generic timer is level-triggered: disable it before
                // returning, or the expired compare value fires forever.
                crate::time::set_timer_mode(cpu, crate::time::TIMER_DISARMED);
                crate::arch::timer_stop();
                crate::time::on_ticks(1);
            }
            _ => {}
        }
        eoi(iar);
        return true;
    }
    if id < 16 {
        crate::smp::on_ipi(id as u8);
        eoi(iar);
        return true;
    }
    if (32..1020).contains(&id) {
        crate::devices::fire_irq_line(id);
    }
    eoi(iar);
    true
}
