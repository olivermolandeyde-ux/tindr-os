// SPDX-License-Identifier: Apache-2.0
//! Local APIC, 8259 mask, HPET / PM-timer reference clock, and the 1 kHz LAPIC timer.

use super::{inl, outb};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use zelqa_acpi::{Acpi, Gas, PhysMem};

pub const VEC_TIMER: u8 = 0x30;
pub const VEC_IPI: u8 = crate::smp::IPI_VECTOR;
pub const VEC_TLB: u8 = 0x32;
pub const VEC_SPURIOUS: u8 = 0xFF;
/// First vector used for PCI INTx lines (16 vectors).
pub const VEC_PCI_BASE: u8 = 0x50;
pub const MAX_PCI_LINES: usize = 24;

const MSR_APIC_BASE: u32 = 0x1B;
const APIC_BASE_X2: u64 = 1 << 10;

const LAPIC_ID: u32 = 0x020;
const LAPIC_TPR: u32 = 0x080;
const LAPIC_EOI: u32 = 0x0B0;
const LAPIC_ICR_LO: u32 = 0x300;
const LAPIC_ICR_HI: u32 = 0x310;
const LAPIC_SVR: u32 = 0x0F0;
const LAPIC_LVT_TIMER: u32 = 0x320;
const LAPIC_TICR: u32 = 0x380;
const LAPIC_TCCR: u32 = 0x390;
const LAPIC_TDCR: u32 = 0x3E0;
const SVR_ENABLE: u32 = 1 << 8;
const LVT_MASKED: u32 = 1 << 16;
const DIVIDE_BY_1: u32 = 0b1011;

const PIC1_DATA: u16 = 0x21;
const PIC2_DATA: u16 = 0xA1;

const HPET_GCID: u32 = 0x00;
const HPET_GCR: u32 = 0x10;
const HPET_COUNTER: u32 = 0xF0;
const HPET_ENABLE: u64 = 1;

const PM_HZ: u64 = 3_579_545;

static LAPIC_BASE: AtomicU64 = AtomicU64::new(0);
/// The firmware handed the local APIC over in x2APIC mode, and it is used that way.
static X2: AtomicBool = AtomicBool::new(false);
static IOAPIC_BASE: AtomicU64 = AtomicU64::new(0);
static IOAPIC_GSI_BASE: AtomicU32 = AtomicU32::new(0);

/// Where each of the sixteen old interrupts arrives, when the firmware says it is not
/// where its number says: the input in the low half, the signal's flags in the high.
static ISA: [AtomicU32; 16] = [const { AtomicU32::new(u32::MAX) }; 16];

#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub kind: ClockKind,
    pub hz: u64,
}

#[derive(Debug, Clone, Copy)]
pub enum ClockKind {
    Hpet { base: u64, period_fs: u64 },
    PmTimer { port: u16, bits32: bool },
}

#[derive(Debug, Clone, Copy)]
pub struct Setup {
    pub lapic: u64,
    pub clock: Clock,
    pub ticks_per_period: u32,
}

fn rdmsr(id: u32) -> u64 {
    let lo: u32;
    let hi: u32;
    // SAFETY: reading an architecturally defined MSR at CPL 0.
    unsafe {
        core::arch::asm!(
            "rdmsr",
            in("ecx") id,
            out("eax") lo,
            out("edx") hi,
            options(nomem, nostack, preserves_flags),
        );
    }
    (u64::from(hi) << 32) | u64::from(lo)
}

fn wrmsr(id: u32, value: u64) {
    let lo = value as u32;
    let hi = (value >> 32) as u32;
    // SAFETY: writing an architecturally defined MSR at CPL 0, with a value we constructed.
    unsafe {
        core::arch::asm!(
            "wrmsr",
            in("ecx") id,
            in("eax") lo,
            in("edx") hi,
            options(nomem, nostack, preserves_flags),
        );
    }
}

fn lapic_ptr(base: u64, off: u32) -> *mut u32 {
    crate::paging::kpa(base + u64::from(off)) as *mut u32
}

fn lapic_read(base: u64, off: u32) -> u32 {
    if X2.load(Ordering::Acquire) {
        return rdmsr(zelqa_sched::x2apic_msr(off)) as u32;
    }
    // SAFETY: `base` is the identified local APIC, identity-mapped as device memory.
    unsafe { core::ptr::read_volatile(lapic_ptr(base, off)) }
}

fn lapic_write(base: u64, off: u32, value: u32) {
    if X2.load(Ordering::Acquire) {
        wrmsr(zelqa_sched::x2apic_msr(off), u64::from(value));
        return;
    }
    // SAFETY: same as `lapic_read`.
    unsafe { core::ptr::write_volatile(lapic_ptr(base, off), value) };
}

/// Masks both 8259 PICs so they cannot inject legacy IRQs once the APIC is on.
pub fn mask_pics() {
    // SAFETY: the 8259 data ports; we write an all-masked mask and do not touch the command port.
    unsafe {
        outb(PIC1_DATA, 0xFF);
        outb(PIC2_DATA, 0xFF);
    }
}

/// Turns this CPU's local APIC on, in the mode the firmware chose.
fn enable_apic(wanted: u64) -> Result<u64, &'static str> {
    let mut msr = rdmsr(MSR_APIC_BASE);
    // The other CPUs follow the first one into x2APIC, which is entered from the
    // enabled xAPIC state.
    if X2.load(Ordering::Acquire) && msr & APIC_BASE_X2 == 0 {
        msr = zelqa_sched::apic_base(msr, msr);
        wrmsr(MSR_APIC_BASE, msr);
        msr |= APIC_BASE_X2;
    }
    if msr & APIC_BASE_X2 != 0 {
        X2.store(true, Ordering::Release);
    }
    let addr = if wanted != 0 { wanted } else { msr & !0xFFF };
    if addr == 0 {
        return Err("local APIC address is zero");
    }
    wrmsr(MSR_APIC_BASE, zelqa_sched::apic_base(msr, addr));
    Ok(addr)
}

/// Sends an interrupt command to the CPU with local APIC id `dest`, and waits until it
/// has gone, where that can be seen.
fn command(base: u64, dest: u32, low: u32) {
    if X2.load(Ordering::Acquire) {
        // SAFETY: a fence, so what the other CPU is told to look at is written first.
        unsafe { core::arch::asm!("mfence", "lfence", options(nostack, preserves_flags)) };
        wrmsr(
            zelqa_sched::x2apic_msr(LAPIC_ICR_LO),
            zelqa_sched::x2apic_command(dest, low),
        );
        return;
    }
    lapic_write(base, LAPIC_ICR_HI, (dest & 0xFF) << 24);
    lapic_write(base, LAPIC_ICR_LO, low);
    for _ in 0..100_000 {
        if lapic_read(base, LAPIC_ICR_LO) & (1 << 12) == 0 {
            break;
        }
        core::hint::spin_loop();
    }
}

/// This CPU's id, which is the whole register in x2APIC mode.
fn own_id(base: u64) -> u32 {
    let id = lapic_read(base, LAPIC_ID);
    if X2.load(Ordering::Acquire) {
        id
    } else {
        id >> 24
    }
}

fn hpet_read(base: u64, off: u32) -> u64 {
    // SAFETY: `base` is the HPET block from the ACPI table, mapped as device memory.
    unsafe { core::ptr::read_volatile((base + u64::from(off)) as *const u64) }
}

fn hpet_write(base: u64, off: u32, value: u64) {
    // SAFETY: same as `hpet_read`.
    unsafe { core::ptr::write_volatile((base + u64::from(off)) as *mut u64, value) };
}

fn enable_hpet(base: u64) -> Result<u64, &'static str> {
    let gcid = hpet_read(base, HPET_GCID);
    let period_fs = gcid >> 32;
    if period_fs == 0 {
        return Err("HPET period is zero");
    }
    let cfg = hpet_read(base, HPET_GCR) | HPET_ENABLE;
    hpet_write(base, HPET_GCR, cfg);
    Ok(period_fs)
}

fn hpet_now(base: u64) -> u64 {
    hpet_read(base, HPET_COUNTER)
}

fn delay_ns(clock: Clock, ns: u64) {
    let start = clock_read(clock);
    while clock_delta_ns(clock, start, clock_read(clock)) < ns {
        core::hint::spin_loop();
    }
}

fn pm_read(port: u16, bits32: bool) -> u64 {
    // SAFETY: `port` is the ACPI PM timer I/O port from the FADT.
    let v = unsafe { inl(port) };
    if bits32 {
        u64::from(v)
    } else {
        u64::from(v & 0x00FF_FFFF)
    }
}

pub fn clock_read(clock: Clock) -> u64 {
    match clock.kind {
        ClockKind::Hpet { base, .. } => hpet_now(base),
        ClockKind::PmTimer { port, bits32 } => pm_read(port, bits32),
    }
}

/// Elapsed nanoseconds from `start` to `end`, handling a wrapping PM timer.
pub fn clock_delta_ns(clock: Clock, start: u64, end: u64) -> u64 {
    match clock.kind {
        ClockKind::Hpet { period_fs, .. } => {
            end.saturating_sub(start).saturating_mul(period_fs) / 1_000_000
        }
        ClockKind::PmTimer { bits32, .. } => {
            let width = if bits32 { 32 } else { 24 };
            let mask = (1u64 << width) - 1;
            let delta = end.wrapping_sub(start) & mask;
            delta.saturating_mul(1_000_000_000) / PM_HZ
        }
    }
}

fn pick_clock<M: PhysMem>(acpi: &Acpi<'_, M>) -> Result<Clock, &'static str> {
    if let Some(h) = acpi.hpet()
        && h.address.space == Gas::SYSTEM_MEMORY
        && h.address.address != 0
    {
        let base = h.address.address;
        crate::paging::map_mmio(base, 0x1000)?;
        let period_fs = enable_hpet(base)?;
        let hz = 1_000_000_000_000_000u64 / period_fs;
        return Ok(Clock {
            kind: ClockKind::Hpet { base, period_fs },
            hz,
        });
    }
    if let Some(pm) = acpi.pm_timer()
        && pm.address.space == Gas::SYSTEM_IO
    {
        let port = u16::try_from(pm.address.address).map_err(|_| "PM timer port is too large")?;
        return Ok(Clock {
            kind: ClockKind::PmTimer {
                port,
                bits32: pm.bits32,
            },
            hz: PM_HZ,
        });
    }
    Err("no HPET or ACPI PM timer")
}

fn calibrate(base: u64, clock: Clock) -> Result<u32, &'static str> {
    lapic_write(base, LAPIC_TDCR, DIVIDE_BY_1);
    lapic_write(base, LAPIC_LVT_TIMER, LVT_MASKED | u32::from(VEC_TIMER));
    lapic_write(base, LAPIC_TICR, u32::MAX);
    let t0 = clock_read(clock);
    delay_ns(clock, 10_000_000);
    let left = lapic_read(base, LAPIC_TCCR);
    let t1 = clock_read(clock);
    lapic_write(base, LAPIC_TICR, 0);
    let used = u32::MAX.wrapping_sub(left);
    let ns = clock_delta_ns(clock, t0, t1);
    if used < 1000 || ns < 1_000_000 {
        return Err("LAPIC timer calibration was too short");
    }
    // Ticks in 1 ms: used * 1e6 / ns.
    let per_ms = u64::from(used).saturating_mul(1_000_000) / ns;
    if per_ms == 0 || per_ms > u64::from(u32::MAX) {
        return Err("LAPIC timer calibration is out of range");
    }
    Ok(per_ms as u32)
}

/// Enables the local APIC, masks the 8259, calibrates the LAPIC timer against HPET or
/// the PM timer, and programmes a 1 kHz periodic interrupt. Interrupts stay masked
/// until the caller enables them.
pub fn init<M: PhysMem>(acpi: &Acpi<'_, M>) -> Result<Setup, &'static str> {
    let madt = acpi.madt().ok_or("no MADT")?;
    if madt.pcat_compat() {
        mask_pics();
    } else {
        // Mask anyway; a firmware that forgot the flag is safer quiet than noisy.
        mask_pics();
    }
    let wanted = madt.local_apic();
    crate::paging::map_mmio(wanted, 0x1000)?;
    for e in madt.entries() {
        if let zelqa_acpi::MadtEntry::IoApic {
            address, gsi_base, ..
        } = e
        {
            crate::paging::map_mmio(u64::from(address), 0x1000)?;
            IOAPIC_BASE.store(u64::from(address), Ordering::Release);
            IOAPIC_GSI_BASE.store(gsi_base, Ordering::Release);
            break;
        }
    }
    for e in madt.entries() {
        if let zelqa_acpi::MadtEntry::SourceOverride { irq, gsi, flags } = e
            && let Some(slot) = ISA.get(usize::from(irq))
        {
            slot.store(gsi & 0xffff | u32::from(flags) << 16, Ordering::Release);
        }
    }
    let base = enable_apic(wanted)?;
    crate::paging::map_mmio(base, 0x1000)?;
    LAPIC_BASE.store(base, Ordering::Release);
    lapic_write(base, LAPIC_TPR, 0);
    lapic_write(base, LAPIC_SVR, SVR_ENABLE | u32::from(VEC_SPURIOUS));
    let clock = pick_clock(acpi)?;
    let ticks_per_period = calibrate(base, clock)?;
    // One-shot, re-armed on every tick against an absolute deadline on the reference
    // clock (see `rearm`). A free-running periodic count silently drops every tick
    // that is delivered more than a period late; under emulation that was 20 %.
    PER_MS.store(ticks_per_period, Ordering::Release);
    LAST_RAW[0].store(clock_read(clock), Ordering::Release);
    ACC_NS[0].store(0, Ordering::Release);
    NEXT_NS[0].store(TICK_NS, Ordering::Release);
    lapic_write(base, LAPIC_LVT_TIMER, u32::from(VEC_TIMER));
    lapic_write(base, LAPIC_TICR, ticks_per_period);
    crate::time::set_timer_mode(0, crate::time::TIMER_PERIODIC);
    Ok(Setup {
        lapic: base,
        clock,
        ticks_per_period,
    })
}

const TICK_NS: u64 = 1_000_000;
/// LAPIC timer counts per millisecond, from calibration.
static PER_MS: AtomicU32 = AtomicU32::new(0);
/// Reference-clock reading at the previous tick, and nanoseconds accumulated since
/// the timer started (deltas, so a wrapping PM timer is fine). One set per CPU.
static LAST_RAW: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];
static ACC_NS: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];
/// Deadline of the next tick on the same nanosecond line.
static NEXT_NS: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];

/// Arms the one-shot LAPIC timer for the next 1 ms deadline and returns how many
/// periods expired. A late interrupt accounts for every missed period in one step
/// and the deadline moves past the reference clock, so no backlog of interrupts
/// causes a burst of scheduler preemptions (D47, D88).
fn rearm(base: u64, cpu: usize) -> u64 {
    let per_ms = u64::from(PER_MS.load(Ordering::Acquire));
    let Some(clock) = crate::time::x86_clock() else {
        lapic_write(base, LAPIC_TICR, per_ms as u32);
        return 1;
    };
    let raw = clock_read(clock);
    let last = LAST_RAW[cpu].swap(raw, Ordering::AcqRel);
    let delta = clock_delta_ns(clock, last, raw);
    let acc = ACC_NS[cpu].fetch_add(delta, Ordering::AcqRel) + delta;
    let mut next = NEXT_NS[cpu].fetch_add(TICK_NS, Ordering::AcqRel) + TICK_NS;
    let mut ticks = 1u64;
    if acc >= next {
        let extra = (acc - next) / TICK_NS + 1;
        let advance = extra.saturating_mul(TICK_NS);
        NEXT_NS[cpu].fetch_add(advance, Ordering::AcqRel);
        next = next.saturating_add(advance);
        ticks = ticks.saturating_add(extra);
    }
    let left_ns = next.saturating_sub(acc);
    let count = (left_ns.saturating_mul(per_ms) / TICK_NS).clamp(1, u64::from(u32::MAX));
    lapic_write(base, LAPIC_TICR, count as u32);
    ticks
}

/// The local APIC id of this CPU.
pub fn id() -> u64 {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base == 0 {
        return 0;
    }
    u64::from(own_id(base))
}

/// Enables the local APIC and the 1 kHz one-shot timer on an application CPU.
pub fn init_ap(cpu: usize) -> Result<(), &'static str> {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base == 0 {
        return Err("local APIC is not initialised");
    }
    let _ = enable_apic(base)?;
    lapic_write(base, LAPIC_TPR, 0);
    lapic_write(base, LAPIC_SVR, SVR_ENABLE | u32::from(VEC_SPURIOUS));
    let per_ms = PER_MS.load(Ordering::Acquire);
    if per_ms == 0 {
        return Err("LAPIC timer is not calibrated");
    }
    if let Some(clock) = crate::time::x86_clock() {
        LAST_RAW[cpu].store(clock_read(clock), Ordering::Release);
    }
    ACC_NS[cpu].store(0, Ordering::Release);
    NEXT_NS[cpu].store(TICK_NS, Ordering::Release);
    lapic_write(base, LAPIC_LVT_TIMER, u32::from(VEC_TIMER));
    lapic_write(base, LAPIC_TICR, per_ms);
    crate::time::set_timer_mode(cpu, crate::time::TIMER_PERIODIC);
    Ok(())
}

/// Stops the periodic tick on this CPU (M16 T2 tickless idle).
pub fn timer_stop() {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base != 0 {
        lapic_write(base, LAPIC_LVT_TIMER, LVT_MASKED | u32::from(VEC_TIMER));
        lapic_write(base, LAPIC_TICR, 0);
    }
}

/// Arms one one-shot LAPIC timer interrupt after `delta_ns` nanoseconds.
pub fn timer_arm_deadline(delta_ns: u64) {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    let per_ms = u64::from(PER_MS.load(Ordering::Acquire));
    if base == 0 || per_ms == 0 {
        return;
    }
    let count = (delta_ns.saturating_mul(per_ms) / 1_000_000).clamp(1, u64::from(u32::MAX));
    lapic_write(base, LAPIC_LVT_TIMER, u32::from(VEC_TIMER));
    lapic_write(base, LAPIC_TICR, count as u32);
}

/// Restarts the periodic 1 kHz tick on this CPU after a stop or a one-shot.
pub fn timer_resume_periodic() {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    let per_ms = PER_MS.load(Ordering::Acquire);
    if base == 0 || per_ms == 0 {
        return;
    }
    let cpu = crate::smp::current_cpu();
    if let Some(clock) = crate::time::x86_clock() {
        LAST_RAW[cpu].store(clock_read(clock), Ordering::Release);
    }
    ACC_NS[cpu].store(0, Ordering::Release);
    NEXT_NS[cpu].store(TICK_NS, Ordering::Release);
    lapic_write(base, LAPIC_LVT_TIMER, u32::from(VEC_TIMER));
    lapic_write(base, LAPIC_TICR, per_ms);
}

/// Sends an INIT IPI to one CPU by its local APIC id.
pub fn send_init(hw_id: u64) {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base != 0 {
        command(base, hw_id as u32, 0x0000_4500);
    }
}

/// Sends a startup IPI (SIPI) with a page vector to one CPU.
pub fn send_startup(hw_id: u64, vector: u8) {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base != 0 {
        command(base, hw_id as u32, u32::from(vector) | 0x0000_4600);
    }
}

/// Sends a fixed-delivery IPI to one CPU by its local APIC id.
pub fn send_ipi(cpu: usize, vector: u8) {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base != 0 {
        let dest = crate::smp::hw_id(cpu) as u32;
        command(base, dest, u32::from(vector) | (1 << 14));
    }
}

/// Acknowledges the current local-APIC interrupt. The spurious vector does not need EOI.
/// Sends a non-maskable interrupt to this CPU (delivery mode NMI, shorthand self).
pub fn send_self_nmi() {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    // Bits 10:8 = 100b (NMI), bits 19:18 = 01b (self).
    command(base, 0, (4 << 8) | (1 << 18));
}

pub fn eoi() {
    let base = LAPIC_BASE.load(Ordering::Acquire);
    if base != 0 {
        lapic_write(base, LAPIC_EOI, 0);
    }
}

fn ioapic_write(base: u64, reg: u32, value: u32) {
    // SAFETY: same as `ioapic_read`; two 32-bit registers select and write one entry.
    unsafe {
        ptr::write_volatile(base as *mut u32, reg);
        ptr::write_volatile((base + 0x10) as *mut u32, value);
    }
}

/// Routes the old interrupt `irq` and gives the input it arrives on. These are edge
/// triggered and active high unless the firmware says otherwise.
pub fn route_isa_irq(irq: u8) -> Option<u32> {
    let said = ISA.get(usize::from(irq))?.load(Ordering::Acquire);
    let (gsi, flags) = match said {
        u32::MAX => (u32::from(irq), 0),
        said => (said & 0xffff, said >> 16),
    };
    route(gsi, (flags & 3 == 3, flags >> 2 & 3 == 3)).then_some(gsi)
}

/// Routes GSI `gsi` to its PCI vector. PCI INTx is level triggered and active
/// low, delivered to the current local APIC. Every device sharing a GSI gets
/// the same vector, and the handler fans the interrupt out to all of them.
pub fn route_pci_irq(gsi: u32) -> bool {
    route(gsi, (false, false))
}

/// `signal` is (active low, level triggered).
fn route(gsi: u32, signal: (bool, bool)) -> bool {
    let base = IOAPIC_BASE.load(Ordering::Acquire);
    if base == 0 || gsi as usize >= MAX_PCI_LINES {
        return false;
    }
    let gsi_base = IOAPIC_GSI_BASE.load(Ordering::Acquire);
    let Some(pin) = gsi.checked_sub(gsi_base).filter(|p| *p < 24) else {
        return false;
    };
    let vector = VEC_PCI_BASE + gsi as u8;
    let lapic = LAPIC_BASE.load(Ordering::Acquire);
    if lapic == 0 {
        return false;
    }
    let dest = own_id(lapic);
    let reg = 0x10 + pin * 2;
    // Edge-triggered: QEMU raises the line again when the device reasserts
    // it after the driver acknowledges the ISR byte. This avoids a level
    // interrupt storm while the driver is not running yet.
    let low = u32::from(vector) | u32::from(signal.0) << 13 | u32::from(signal.1) << 15;
    ioapic_write(base, reg + 1, dest << 24);
    ioapic_write(base, reg, low);
    true
}

pub fn handle_irq(vector: u64) -> bool {
    let v = vector as u8;
    if (VEC_PCI_BASE..VEC_PCI_BASE + MAX_PCI_LINES as u8).contains(&v) {
        let gsi = u32::from(v - VEC_PCI_BASE);
        crate::devices::fire_irq_line(gsi);
        eoi();
        return true;
    }
    match vector as u8 {
        VEC_TIMER => {
            crate::time::note_timer_irq();
            let cpu = crate::smp::current_cpu();
            match crate::time::timer_mode(cpu) {
                crate::time::TIMER_PERIODIC => {
                    let ticks = rearm(LAPIC_BASE.load(Ordering::Acquire), cpu);
                    crate::time::on_ticks(ticks);
                }
                crate::time::TIMER_DEADLINE => {
                    crate::time::set_timer_mode(cpu, crate::time::TIMER_DISARMED);
                    crate::arch::timer_stop();
                    crate::time::on_ticks(1);
                }
                _ => {}
            }
            eoi();
            true
        }
        VEC_IPI | VEC_TLB => {
            crate::smp::on_ipi(vector as u8);
            eoi();
            true
        }
        VEC_SPURIOUS => true,
        v if v >= 32 => {
            eoi();
            true
        }
        _ => false,
    }
}
