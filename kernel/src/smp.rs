// SPDX-License-Identifier: Apache-2.0
//! CPU discovery, per-CPU state and inter-processor interrupts (M5 T3–T5).

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use zelqa_acpi::{Acpi, MadtEntry};
use zelqa_bootinfo::BootInfo;

/// Most CPUs the kernel supports (QEMU tests use four vCPUs).
pub const MAX_CPUS: usize = 4;

/// Low physical page used by the x86-64 AP startup trampoline (reserved in `memory`).
#[cfg(target_arch = "x86_64")]
pub const TRAMPOLINE_PA: u64 = 0x8000;
/// Low physical page holding the x86-64 AP mailbox (inside the trampoline page).
#[cfg(target_arch = "x86_64")]
pub const MAILBOX_PA: u64 = 0x8F00;
/// Offset of the AP mailbox inside the AArch64 trampoline frame.
#[cfg(target_arch = "aarch64")]
pub const MAILBOX_OFF: u64 = 0x800;
/// Vector used for reschedule IPIs.
#[cfg(target_arch = "x86_64")]
pub const IPI_VECTOR: u8 = 0x31;
/// SGI number used for reschedule IPIs on AArch64.
#[cfg(target_arch = "aarch64")]
pub const IPI_VECTOR: u8 = 0;
/// Vector used for TLB shootdown IPIs.
#[cfg(target_arch = "x86_64")]
pub const TLB_VECTOR: u8 = 0x32;
/// SGI number used for TLB shootdown on AArch64.
#[cfg(target_arch = "aarch64")]
pub const TLB_VECTOR: u8 = 1;

/// Per-CPU data reached through GS on x86-64 and TPIDR_EL1 on AArch64.
/// The first three fields have fixed offsets used by the x86-64 syscall stub.
#[repr(C, align(64))]
pub struct PerCpu {
    /// Offset 0: this CPU's index.
    pub index: AtomicU64,
    /// Offset 8: kernel stack top for `syscall` entry.
    pub syscall_kernel_rsp: AtomicU64,
    /// Offset 16: user stack saved by `syscall` entry.
    pub syscall_user_rsp: AtomicU64,
}

impl core::fmt::Debug for PerCpu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PerCpu")
            .field("index", &self.index.load(Ordering::Relaxed))
            .finish()
    }
}

static PERCPU: [PerCpu; MAX_CPUS] = [const {
    PerCpu {
        index: AtomicU64::new(0),
        syscall_kernel_rsp: AtomicU64::new(0),
        syscall_user_rsp: AtomicU64::new(0),
    }
}; MAX_CPUS];

struct Cpu {
    hw_id: AtomicU64,
    present: AtomicBool,
    online: AtomicBool,
}

impl core::fmt::Debug for Cpu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Cpu")
            .field("hw_id", &self.hw_id.load(Ordering::Relaxed))
            .field("online", &self.online.load(Ordering::Relaxed))
            .finish()
    }
}

static CPUS: [Cpu; MAX_CPUS] = [const {
    Cpu {
        hw_id: AtomicU64::new(0),
        present: AtomicBool::new(false),
        online: AtomicBool::new(false),
    }
}; MAX_CPUS];
static COUNT: AtomicUsize = AtomicUsize::new(0);
static ONLINE_MASK: AtomicU32 = AtomicU32::new(0);
#[cfg(target_arch = "aarch64")]
static PSCI_SMC: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);

/// True once the boot CPU's per-CPU register has been programmed.
pub fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

/// Address of the per-CPU block for `cpu` (used to program GS_BASE).
#[cfg(target_arch = "x86_64")]
pub fn percpu_addr(cpu: usize) -> u64 {
    &PERCPU[cpu] as *const PerCpu as u64
}

/// The CPU this code is running on.
pub fn current_cpu() -> usize {
    crate::arch::cpu_index()
}

/// Sets the per-CPU index for `cpu` and programs the architecture's per-CPU register.
pub fn set_current_cpu(cpu: usize) {
    PERCPU[cpu].index.store(cpu as u64, Ordering::Release);
    crate::arch::set_current_cpu(cpu);
}

#[cfg(target_arch = "x86_64")]
pub fn set_syscall_kernel_rsp(cpu: usize, top: u64) {
    PERCPU[cpu].syscall_kernel_rsp.store(top, Ordering::Release);
}

pub fn cpu_count() -> usize {
    COUNT.load(Ordering::Acquire)
}

#[cfg(target_arch = "x86_64")]
pub fn hw_id(cpu: usize) -> u64 {
    CPUS.get(cpu)
        .map(|c| c.hw_id.load(Ordering::Acquire))
        .unwrap_or(0)
}

pub fn is_online(cpu: usize) -> bool {
    CPUS.get(cpu)
        .is_some_and(|c| c.online.load(Ordering::Acquire))
}

pub fn online_mask() -> u32 {
    ONLINE_MASK.load(Ordering::Acquire)
}

pub fn mark_online(cpu: usize) {
    if let Some(c) = CPUS.get(cpu) {
        c.online.store(true, Ordering::Release);
        ONLINE_MASK.fetch_or(1 << cpu, Ordering::AcqRel);
    }
}

#[cfg(target_arch = "aarch64")]
pub fn psci_uses_smc() -> bool {
    PSCI_SMC.load(Ordering::Acquire)
}

#[cfg(target_arch = "x86_64")]
fn discover_x86(acpi: Option<&Acpi<'_, crate::phys::Identity<'_>>>) -> ([u64; MAX_CPUS], usize) {
    let mut ids = [0u64; MAX_CPUS];
    let mut n = 0usize;
    if let Some(a) = acpi
        && let Some(madt) = a.madt()
    {
        for e in madt.entries() {
            if let MadtEntry::LocalApic { apic_id, .. } = e
                && e.enabled()
                && n < MAX_CPUS
                && !ids[..n].contains(&u64::from(apic_id))
            {
                ids[n] = u64::from(apic_id);
                n += 1;
            }
        }
    }
    let bsp = crate::arch::apic::id();
    if let Some(pos) = ids[..n].iter().position(|&id| id == bsp) {
        ids.swap(0, pos);
    } else if n == 0 {
        ids[0] = bsp;
        n = 1;
    }
    (ids, n)
}

#[cfg(target_arch = "aarch64")]
fn discover_arm(
    bi: &BootInfo,
    acpi: Option<&Acpi<'_, crate::phys::Identity<'_>>>,
    mem: &crate::phys::Identity<'_>,
) -> ([u64; MAX_CPUS], usize) {
    use zelqa_acpi::PhysMem as _;
    let mut ids = [0u64; MAX_CPUS];
    let mut n = 0usize;
    if let Some(a) = acpi
        && let Some(madt) = a.madt()
    {
        for e in madt.entries() {
            if let MadtEntry::Gicc { mpidr, .. } = e
                && e.enabled()
                && n < MAX_CPUS
                && !ids[..n].contains(&mpidr)
            {
                ids[n] = mpidr;
                n += 1;
            }
        }
    }
    // ACPI GICC entries may omit MPIDR on some firmware; the device tree still has
    // the CPU nodes. Prefer the tree when it lists more CPUs.
    if bi.device_tree != 0
        && let Some(header) = mem.read(bi.device_tree, 40)
        && let Some(size) = zelqa_fdt::total_size(header)
        && let Some(bytes) = mem.read(bi.device_tree, size)
        && let Ok(fdt) = zelqa_fdt::Fdt::new(bytes)
    {
        let mut dt_ids = [0u64; MAX_CPUS];
        if let Ok(dn) = fdt.cpu_mpidrs(&mut dt_ids)
            && dn > n
        {
            ids = dt_ids;
            n = dn;
        }
        if let Ok(Some(method)) = fdt.psci_method() {
            PSCI_SMC.store(method == zelqa_fdt::PsciMethod::Smc, Ordering::Release);
        }
    }
    let bsp = crate::arch::mpidr();
    if let Some(pos) = ids[..n].iter().position(|&id| id == bsp) {
        ids.swap(0, pos);
    } else if n == 0 {
        ids[0] = bsp;
        n = 1;
    }
    (ids, n)
}

/// Discovers every CPU from the MADT or the device tree, sets up the boot CPU's
/// per-CPU block, and starts the application processors.
pub fn init(
    bi: &BootInfo,
    acpi: Option<&Acpi<'_, crate::phys::Identity<'_>>>,
    mem: &crate::phys::Identity<'_>,
) -> Result<(), &'static str> {
    #[cfg(target_arch = "x86_64")]
    let (ids, n) = {
        let _ = (bi, mem);
        discover_x86(acpi)
    };
    #[cfg(target_arch = "aarch64")]
    let (ids, n) = discover_arm(bi, acpi, mem);
    if n == 0 {
        return Err("no CPUs found");
    }
    COUNT.store(n, Ordering::Release);
    for (i, &id) in ids.iter().take(n).enumerate() {
        CPUS[i].hw_id.store(id, Ordering::Release);
        CPUS[i].present.store(true, Ordering::Release);
    }
    set_current_cpu(0);
    READY.store(true, Ordering::Release);
    mark_online(0);
    crate::log::serial_line(format_args!(
        "cpus: {n} present (ids {:#x}, {:#x}, {:#x}, {:#x})",
        ids[0], ids[1], ids[2], ids[3]
    ));
    crate::weave::ensure_idle_stacks()?;
    let mut failed = false;
    for (i, &id) in ids.iter().enumerate().take(n).skip(1) {
        if let Err(why) = crate::arch::bring_up_ap(i, id) {
            crate::log::serial_line(format_args!("cpu {i}: bring-up failed ({why})"));
            failed = true;
        }
    }
    if failed {
        return Err("not every CPU came online");
    }
    crate::log::serial_line(format_args!("cpus: {n} online (mask {:#x})", online_mask()));
    Ok(())
}

/// Sends a fixed IPI vector to one CPU.
pub fn send_ipi(cpu: usize, vector: u8) {
    if cpu < cpu_count() && is_online(cpu) {
        crate::arch::send_ipi(cpu, vector);
    }
}

/// Sends a fixed IPI vector to every online CPU except this one.
pub fn send_ipi_all_others(vector: u8) {
    let me = current_cpu();
    for cpu in 0..cpu_count() {
        if cpu != me && is_online(cpu) {
            crate::arch::send_ipi(cpu, vector);
        }
    }
}

static AP_TIMERS: AtomicBool = AtomicBool::new(false);

/// Lets idle application CPUs start their per-CPU timers (M5 SMP tests only).
pub fn enable_ap_timers() {
    AP_TIMERS.store(true, Ordering::Release);
    send_ipi_all_others(IPI_VECTOR);
}

/// Returns whether application CPUs have been asked to start their timers.
#[cfg(target_arch = "aarch64")]
pub fn ap_timers_enabled() -> bool {
    AP_TIMERS.load(Ordering::Acquire)
}

/// Called from the architecture IRQ stub for an IPI vector.
pub fn on_ipi(vector: u8) {
    if vector == TLB_VECTOR {
        crate::paging::on_tlb_ipi();
    } else {
        crate::weave::on_ipi();
    }
}
