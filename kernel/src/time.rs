// SPDX-License-Identifier: Apache-2.0
//! Monotonic clock (`now()` in nanoseconds) and the 1 kHz tick (D35).

use core::sync::atomic::{AtomicU64, Ordering};
use tindr_acpi::Acpi;
use tindr_bootinfo::BootInfo;
use tindr_design::spring::Spring;

#[cfg(target_arch = "x86_64")]
use crate::arch::apic;
#[cfg(target_arch = "aarch64")]
use crate::arch::gic;

static TICKS: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];
static EPOCH_HW: AtomicU64 = AtomicU64::new(0);
static HZ: AtomicU64 = AtomicU64::new(0);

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
    TICKS[cpu].fetch_add(n, Ordering::Relaxed);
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

/// Monotonic nanoseconds since the timer was initialised. Zero before `init`.
pub fn now() -> u64 {
    hw_now().unwrap_or(0)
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
            tindr_fdt::GicKind::V2 => "GICv2",
            tindr_fdt::GicKind::V3 => "GICv3",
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
