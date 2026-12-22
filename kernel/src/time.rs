// SPDX-License-Identifier: Apache-2.0
//! Monotonic clock (`now()` in nanoseconds) and the 1 kHz tick (D35).

use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use zelqa_acpi::Acpi;
use zelqa_bootinfo::BootInfo;
use zelqa_design::spring::Spring;

#[cfg(target_arch = "x86_64")]
use crate::arch::apic;
#[cfg(target_arch = "aarch64")]
use crate::arch::gic;

static TICKS: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];
static EPOCH_HW: AtomicU64 = AtomicU64::new(0);
static HZ: AtomicU64 = AtomicU64::new(0);

/// Per-CPU timer mode (M16 T2 tickless kernel).
/// The periodic scheduler tick runs while Weaves are runnable; an idle CPU
/// with no work and no deadline stops its timer, and an explicit deadline is a
/// single one-shot interrupt that is not re-armed.
pub const TIMER_PERIODIC: u8 = 0;
pub const TIMER_DISARMED: u8 = 1;
pub const TIMER_DEADLINE: u8 = 2;
static TIMER_MODE: [AtomicU8; crate::smp::MAX_CPUS] =
    [const { AtomicU8::new(TIMER_PERIODIC) }; crate::smp::MAX_CPUS];
/// Timer interrupts delivered per CPU, used by the tickless test and profiling.
static TIMER_IRQS: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];

/// Current timer mode for `cpu`.
pub fn timer_mode(cpu: usize) -> u8 {
    TIMER_MODE
        .get(cpu)
        .map_or(TIMER_DISARMED, |m| m.load(Ordering::Acquire))
}

/// Records the timer mode for `cpu`.
pub fn set_timer_mode(cpu: usize, mode: u8) {
    if let Some(m) = TIMER_MODE.get(cpu) {
        m.store(mode, Ordering::Release);
    }
}

/// Counts one timer interrupt on this CPU (called by the architecture IRQ stub).
pub fn note_timer_irq() {
    let cpu = crate::smp::current_cpu();
    if let Some(c) = TIMER_IRQS.get(cpu) {
        c.fetch_add(1, Ordering::Relaxed);
    }
}

/// Timer interrupts delivered on this CPU since the timer started.
pub fn timer_irqs() -> u64 {
    TIMER_IRQS[crate::smp::current_cpu()].load(Ordering::Relaxed)
}

/// Stops the periodic tick on this CPU (tickless idle).
pub fn idle_stop_tick() {
    let cpu = crate::smp::current_cpu();
    if timer_mode(cpu) == TIMER_PERIODIC {
        let was = crate::arch::irq_save();
        if timer_mode(cpu) == TIMER_PERIODIC {
            set_timer_mode(cpu, TIMER_DISARMED);
            crate::arch::timer_stop();
        }
        crate::arch::irq_restore(was);
    }
}

/// Re-enables the periodic tick on this CPU if idle stopped it or slept until a deadline.
pub fn ensure_tick_running() {
    let cpu = crate::smp::current_cpu();
    if timer_mode(cpu) != TIMER_PERIODIC {
        let was = crate::arch::irq_save();
        if timer_mode(cpu) != TIMER_PERIODIC {
            // Set the mode before arming: an interrupt that arrives right after
            // the arm must see PERIODIC and rearm, not DISARMED and drop the tick.
            set_timer_mode(cpu, TIMER_PERIODIC);
            crate::arch::timer_resume_periodic();
        }
        crate::arch::irq_restore(was);
    }
}

/// Arms one one-shot timer interrupt `delta_ns` from now on this CPU. The
/// mode is set before the hardware is armed, with IRQs masked, so a handler
/// can never see a stale mode next to the new deadline.
pub fn arm_one_shot(delta_ns: u64) {
    let cpu = crate::smp::current_cpu();
    let was = crate::arch::irq_save();
    set_timer_mode(cpu, TIMER_DEADLINE);
    crate::arch::timer_arm_deadline(delta_ns);
    crate::arch::irq_restore(was);
}

/// Resumes the periodic tick after a stopped or one-shot timer.
pub fn resume_periodic() {
    let cpu = crate::smp::current_cpu();
    let was = crate::arch::irq_save();
    // Mode first, so the handler never sees DISARMED with the timer armed.
    set_timer_mode(cpu, TIMER_PERIODIC);
    crate::arch::timer_resume_periodic();
    crate::arch::irq_restore(was);
}

#[cfg(target_arch = "x86_64")]
static X86_CLOCK: spin_cell::ClockCell = spin_cell::ClockCell::new();

#[cfg(target_arch = "x86_64")]
mod spin_cell {
    use super::apic;
    use core::sync::atomic::{AtomicBool, Ordering};

    pub struct ClockCell {
        set: AtomicBool,
        value: core::cell::UnsafeCell<Option<apic::Clock>>,
    }
    // SAFETY: written once in `init` before IRQs are enabled; afterwards only read.
    unsafe impl Sync for ClockCell {}
    impl ClockCell {
        pub const fn new() -> Self {
            ClockCell {
                set: AtomicBool::new(false),
                value: core::cell::UnsafeCell::new(None),
            }
        }
        pub fn set(&self, c: apic::Clock) {
            // SAFETY: single-threaded init, interrupts masked.
            unsafe { *self.value.get() = Some(c) };
            self.set.store(true, Ordering::Release);
        }
        pub fn get(&self) -> Option<apic::Clock> {
            if self.set.load(Ordering::Acquire) {
                // SAFETY: the cell is frozen after `set`.
                unsafe { *self.value.get() }
            } else {
                None
            }
        }
    }
}

/// What `init` found, for the log and the timer test.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct Info {
    pub interrupt: &'static str,
    pub clock: &'static str,
    pub clock_hz: u64,
    pub from_dt: bool,
}

static FROM_DT: AtomicU64 = AtomicU64::new(0);

/// Called from the architecture IRQ stub with the number of timer periods that
/// expired since the previous interrupt. A delayed interrupt accounts for every
/// missed period at once, so the tick count still matches the clock without the
/// scheduler being preempted again and again within microseconds (D88).
pub fn on_ticks(n: u64) {
    if n == 0 {
        return;
    }
    let cpu = crate::smp::current_cpu();
    let before = TICKS[cpu].fetch_add(n, Ordering::Relaxed);
    // Every 8 ms, on one CPU: 125 Hz is how often a mouse reports.
    if cpu == 0 && before / 8 != (before + n) / 8 {
        crate::devices::poll_usb();
    }
    if cpu == 0 {
        crate::ipc::ring_alarms(now());
    }
    crate::weave::on_tick_n(n);
}

/// Periodic ticks since the timer was started (1 kHz) on this CPU.
pub fn tick_count() -> u64 {
    TICKS[crate::smp::current_cpu()].load(Ordering::Relaxed)
}

/// Ticks counted on `cpu`.
pub fn ticks_of(cpu: usize) -> u64 {
    TICKS
        .get(cpu)
        .map(|t| t.load(Ordering::Relaxed))
        .unwrap_or(0)
}

/// The reference clock, once `init` has picked it (used by the tick to re-arm).
#[cfg(target_arch = "x86_64")]
pub fn x86_clock() -> Option<apic::Clock> {
    X86_CLOCK.get()
}

fn hw_now() -> Option<u64> {
    #[cfg(target_arch = "x86_64")]
    {
        let c = X86_CLOCK.get()?;
        let t = apic::clock_read(c);
        Some(apic::clock_delta_ns(c, EPOCH_HW.load(Ordering::Relaxed), t))
    }
    #[cfg(target_arch = "aarch64")]
    {
        let hz = HZ.load(Ordering::Relaxed);
        if hz == 0 {
            return None;
        }
        let t = crate::arch::ticks();
        let start = EPOCH_HW.load(Ordering::Relaxed);
        Some(t.saturating_sub(start).saturating_mul(1_000_000_000) / hz)
    }
}

/// The machine's wall clock when `now()` was zero, in seconds since 1970; 0 if unknown.
static WALL_BASE: AtomicU64 = AtomicU64::new(0);

/// Remembers what the machine's clock said at boot.
pub fn set_wall(seconds: u64) {
    WALL_BASE.store(
        seconds.saturating_sub(now() / 1_000_000_000),
        Ordering::Relaxed,
    );
}

/// Seconds since 1970 on the wall clock, if the machine has one.
pub fn wall() -> Option<u64> {
    match WALL_BASE.load(Ordering::Relaxed) {
        0 => None,
        base => Some(base + now() / 1_000_000_000),
    }
}

/// Monotonic nanoseconds since the timer was initialised. Zero before `init`.
pub fn now() -> u64 {
    hw_now().unwrap_or(0)
}

/// M16 T2: proves the tickless design. With the periodic tick stopped, no
/// timer interrupt arrives during a quiet window. A one-shot deadline wakes
/// the CPU exactly once, on time, and does not repeat. The periodic tick then
/// resumes and keeps counting.
pub fn test_tickless() -> Result<(), &'static str> {
    if HZ.load(Ordering::Acquire) == 0 {
        return Err("the timer was not initialised");
    }
    const QUIET_NS: u64 = 30_000_000;
    const DEADLINE_NS: u64 = 60_000_000;
    const LATE_MAX_NS: u64 = 15_000_000;
    let cpu = crate::smp::current_cpu();
    // 1. Quiet window with no timer programmed: no timer interrupt at all.
    // `idle_stop_tick` masks around the stop so a tick cannot be rearmed by the
    // handler; let any tick that was already pending land before the baseline.
    idle_stop_tick();
    if timer_mode(cpu) != TIMER_DISARMED {
        return Err("the periodic tick was not running before the tickless test");
    }
    let settle = now();
    while now().saturating_sub(settle) < 2_000_000 {
        core::hint::spin_loop();
    }
    let irq0 = timer_irqs();
    let t0 = now();
    // Halt once with the tick parked and wake through a self-IPI, not a timer.
    // This exercises HLT/WFI with the periodic timer stopped and proves the
    // wakeup is an IPI while the timer interrupt count stays unchanged.
    let _was = crate::arch::irq_save();
    crate::smp::send_ipi(cpu, crate::smp::IPI_VECTOR);
    crate::arch::wait_for_interrupt();
    while now().saturating_sub(t0) < QUIET_NS {
        core::hint::spin_loop();
    }
    let quiet = now().saturating_sub(t0);
    if timer_irqs() != irq0 {
        return Err("a timer interrupt fired while the tick was stopped");
    }
    if quiet < QUIET_NS {
        return Err("the reference clock did not advance in the quiet window");
    }
    // 2. One-shot deadline: exactly one interrupt, no later than the tolerance.
    // `arm_one_shot` masks IRQs and sets the mode before arming, so the mode
    // and hardware deadline are never split. The wait loop checks the condition
    // with interrupts masked and then parks the CPU; wait_for_interrupt closes
    // the lost-wakeup window on both architectures (x86 STI;HLT, AArch64 WFI
    // wakes on a masked pending IRQ, then DAIFClr takes it).
    let irq1 = timer_irqs();
    let start = now();
    let deadline = start + DEADLINE_NS;
    arm_one_shot(DEADLINE_NS);
    loop {
        let was = crate::arch::irq_save();
        if timer_mode(cpu) == TIMER_DISARMED {
            crate::arch::irq_restore(was);
            break;
        }
        crate::arch::wait_for_interrupt();
    }
    let woke = now();
    let irqs = timer_irqs().saturating_sub(irq1);
    if irqs != 1 {
        return Err("the one-shot deadline did not wake the CPU exactly once");
    }
    let late = woke.saturating_sub(deadline);
    if late > LATE_MAX_NS {
        return Err("the one-shot deadline woke too late");
    }
    if timer_mode(cpu) != TIMER_DISARMED {
        return Err("the one-shot timer was re-armed after firing");
    }
    // 3. The one-shot does not repeat, and the periodic tick resumes cleanly.
    let irq2 = timer_irqs();
    let q0 = now();
    while now().saturating_sub(q0) < QUIET_NS {
        core::hint::spin_loop();
    }
    if timer_irqs() != irq2 {
        return Err("the one-shot timer repeated");
    }
    resume_periodic();
    let ticks0 = tick_count();
    let s0 = now();
    while tick_count() == ticks0 && now().saturating_sub(s0) < 50_000_000 {
        crate::arch::wait_for_interrupt();
    }
    if tick_count() == ticks0 {
        return Err("the periodic tick did not resume");
    }
    crate::kprintln!(
        "tickless: no timer IRQ in {} ms quiet; one-shot woke {} us after deadline; no repeat; tick resumed",
        quiet / 1_000_000,
        late / 1000
    );
    Ok(())
}

/// Enables the interrupt controller and the 1 kHz tick, and starts the monotonic clock.
pub fn init(
    bi: &BootInfo,
    acpi: Option<&Acpi<'_, crate::phys::Identity<'_>>>,
    mem: &crate::phys::Identity<'_>,
) -> Result<Info, &'static str> {
    #[cfg(target_arch = "x86_64")]
    {
        let _ = (bi, mem);
        let acpi = acpi.ok_or("no ACPI tables; cannot find the local APIC or a reference timer")?;
        let setup = apic::init(acpi)?;
        let (clock_name, hz) = match setup.clock.kind {
            apic::ClockKind::Hpet { .. } => ("HPET", setup.clock.hz),
            apic::ClockKind::PmTimer { .. } => ("ACPI PM timer", setup.clock.hz),
        };
        X86_CLOCK.set(setup.clock);
        HZ.store(hz, Ordering::Release);
        EPOCH_HW.store(apic::clock_read(setup.clock), Ordering::Release);
        TICKS[0].store(0, Ordering::Release);
        crate::kprintln!("interrupt: local APIC at {:#x}, 8259 masked", setup.lapic);
        crate::kprintln!("timer: LAPIC 1 kHz tick, reference {clock_name} {hz} Hz");
        let _ = setup.ticks_per_period;
        Ok(Info {
            interrupt: "local APIC",
            clock: clock_name,
            clock_hz: hz,
            from_dt: false,
        })
    }
    #[cfg(target_arch = "aarch64")]
    {
        let setup = gic::init(bi, acpi, mem)?;
        let kind = match setup.kind {
            zelqa_fdt::GicKind::V2 => "GICv2",
            zelqa_fdt::GicKind::V3 => "GICv3",
        };
        let src = if setup.from_dt { "device tree" } else { "ACPI" };
        HZ.store(setup.freq, Ordering::Release);
        EPOCH_HW.store(crate::arch::ticks(), Ordering::Release);
        TICKS[0].store(0, Ordering::Release);
        FROM_DT.store(u64::from(setup.from_dt), Ordering::Release);
        // Stable wording on screen (D49); the host-dependent details go to serial.
        crate::kprintln!("interrupt: GIC online ({src})");
        crate::kprintln!("timer: generic timer, 1 kHz");
        crate::log::serial_line(format_args!(
            "interrupt: {kind} GICD {:#x} iface {:#x}; timer GSIV {}, CNTFRQ {} Hz",
            setup.gicd, setup.cpu_or_redist, setup.timer_gsiv, setup.freq
        ));
        Ok(Info {
            interrupt: kind,
            clock: "CNTVCT",
            clock_hz: setup.freq,
            from_dt: setup.from_dt,
        })
    }
}

/// The fraction the tick count may deviate from the independent clock (2 %).
pub const TIMER_TOLERANCE_PERCENT: u64 = 2;

/// How long the timer test samples, in nanoseconds.
pub const TIMER_WINDOW_NS: u64 = 200_000_000;

/// Waits until `now()` has advanced by at least `ns`, sleeping on the timer IRQ.
pub fn wait_ns(ns: u64) {
    let start = now();
    while now().saturating_sub(start) < ns {
        crate::arch::wait_for_interrupt();
    }
}

/// Compares the 1 kHz tick against the independent hardware clock over a short window.
pub fn test_timer() -> Result<(), &'static str> {
    if HZ.load(Ordering::Acquire) == 0 {
        return Err("the timer was not initialised");
    }
    // Let a couple of ticks land so we are in steady periodic mode.
    wait_ns(5_000_000);
    let t0 = tick_count();
    let n0 = now();
    wait_ns(TIMER_WINDOW_NS);
    let t1 = tick_count();
    let n1 = now();
    let ticks = t1.saturating_sub(t0);
    let elapsed = n1.saturating_sub(n0);
    if elapsed < TIMER_WINDOW_NS / 2 {
        return Err("the independent clock did not advance");
    }
    if ticks < 2 {
        return Err("the 1 kHz tick did not fire");
    }
    // expected ticks = elapsed_ns / 1e6
    let expected = elapsed / 1_000_000;
    let diff = ticks.abs_diff(expected);
    crate::kprintln!("timer: {ticks} ticks in {elapsed} ns (expected {expected}, error {diff})");
    // |ticks * 1e6 - elapsed| / elapsed <= 2 %
    let ns_from_ticks = ticks.saturating_mul(1_000_000);
    if ns_from_ticks.abs_diff(elapsed).saturating_mul(100) > TIMER_TOLERANCE_PERCENT * elapsed {
        return Err("tick count disagrees with the independent clock by more than 2 %");
    }
    Ok(())
}

/// Like [`test_timer`], but the interrupt controller and timer must have come from the
/// device tree (no ACPI).
pub fn test_no_dt_gic() -> Result<(), &'static str> {
    if FROM_DT.load(Ordering::Acquire) == 0 {
        return Err("the GIC and timer were not found through the device tree");
    }
    test_timer()
}

/// Eases the boot-screen bar from `from` to `to` (thousandths) using the motion-token
/// spring, drawing a new frame when the timer fires. No-op without a screen or a timer.
pub fn animate_boot_progress(from: u32, to: u32) {
    if crate::screen::is_up() && HZ.load(Ordering::Acquire) != 0 {
        let mut spring = Spring::new(from);
        spring.set_target(to);
        crate::screen::boot(spring.progress());
        let mut last = tick_count();
        let guard = tick_count().saturating_add(2_000); // 2 s fail-safe
        while !spring.settled() && tick_count() < guard {
            crate::arch::wait_for_interrupt();
            let now = tick_count();
            let dt = now.saturating_sub(last);
            if dt == 0 {
                continue;
            }
            last = now;
            spring.step_by(dt.min(100) as u32);
            crate::screen::boot(spring.progress());
        }
        crate::screen::boot(to);
    } else {
        crate::screen::boot(to);
    }
}
