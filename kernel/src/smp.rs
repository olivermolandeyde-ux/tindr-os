// SPDX-License-Identifier: Apache-2.0
//! Secondary CPUs, TLB shootdown, and the CPU index (M5, D76).

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const MAX_CPUS: usize = tindr_sched::MAX_CPUS;

static ONLINE: AtomicUsize = AtomicUsize::new(1);
static BOOTED: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicUsize = AtomicUsize::new(0);
static APIC_ID: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];
static FOUND: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];
static FOUND_N: AtomicUsize = AtomicUsize::new(0);
static SHOOT_VA: AtomicU64 = AtomicU64::new(0);
static SHOOT_NEED: AtomicU32 = AtomicU32::new(0);
static SHOOT_ACK: AtomicU32 = AtomicU32::new(0);
static DROP_ACK: AtomicBool = AtomicBool::new(false);
static SHOOT_HITS: AtomicU32 = AtomicU32::new(0);

/// Index of the CPU that is running this code. The boot CPU is 0 until the
/// firmware id table is filled, and stays 0 after that.
pub fn cpu_index() -> usize {
    let mine = this_id();
    for (i, id) in APIC_ID.iter().enumerate() {
        if id.load(Ordering::Acquire) == mine {
            return i;
        }
    }
    0
}

pub fn online() -> usize {
    ONLINE.load(Ordering::Acquire).min(MAX_CPUS)
}

fn this_id() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        u64::from(crate::arch::apic::local_id())
    }
    #[cfg(target_arch = "aarch64")]
    {
        crate::arch::ap::mpidr()
    }
}

/// Starts the other CPUs named by the MADT. Returns how many are online,
/// including the boot CPU. A CPU that does not answer is left offline.
pub fn start() -> usize {
    if BOOTED.swap(true, Ordering::AcqRel) {
        return online();
    }
    APIC_ID[0].store(this_id(), Ordering::Release);
    let others = firmware_cpus();
    for (n, id) in others.into_iter().enumerate() {
        if id == u64::MAX {
            break;
        }
        let cpu = n + 1;
        if cpu >= MAX_CPUS {
            break;
        }
        let stack = match crate::paging::map_kernel_stack(tindr_sched::MAX_WEAVES + MAX_CPUS + cpu)
        {
            Ok(top) => top,
            Err(why) => {
                crate::kprintln!("smp: cpu {cpu} has no stack ({why})");
                continue;
            }
        };
        NEXT.store(cpu, Ordering::Release);
        crate::kprintln!("smp: starting cpu {cpu} id {id:#x}");
        let before = ONLINE.load(Ordering::Acquire);
        let Some(exec) = boot_one(cpu, id, stack) else {
            crate::kprintln!("smp: cpu {cpu} did not start");
            continue;
        };
        let mut up = false;
        for _ in 0..50_000_000 {
            if ONLINE.load(Ordering::Acquire) > before {
                up = true;
                break;
            }
            core::hint::spin_loop();
        }
        if up {
            crate::kprintln!("smp: cpu {cpu} online");
        } else {
            crate::kprintln!("smp: cpu {cpu} timed out");
        }
        // The stub has either entered the higher half or given up.
        let _ = crate::paging::identity_execute(exec, false);
        let _ = shootdown(exec);
    }
    let n = online();
    crate::kprintln!("smp: {n} cpus online");
    n
}

/// Remembers every enabled CPU except the boot CPU. Called once the local
/// interrupt controller is on, so [`this_id`] can name the boot CPU.
pub fn record(acpi: &tindr_acpi::Acpi<'_, crate::phys::Identity<'_>>) {
    let Some(madt) = acpi.madt() else {
        return;
    };
    let bsp = this_id();
    APIC_ID[0].store(bsp, Ordering::Release);
    let mut n = 0usize;
    for entry in madt.entries() {
        if !entry.enabled() || n >= MAX_CPUS {
            continue;
        }
        let id = match entry {
            tindr_acpi::MadtEntry::LocalApic { apic_id, .. } => u64::from(apic_id),
            tindr_acpi::MadtEntry::Gicc { mpidr, .. } => mpidr & 0x0000_00FF_00FF_FFFF,
            _ => continue,
        };
        if id == bsp {
            continue;
        }
        FOUND[n].store(id, Ordering::Release);
        n += 1;
    }
    FOUND_N.store(n, Ordering::Release);
}

fn firmware_cpus() -> [u64; MAX_CPUS] {
    let mut out = [u64::MAX; MAX_CPUS];
    let n = FOUND_N.load(Ordering::Acquire).min(MAX_CPUS);
    for i in 0..n {
        out[i] = FOUND[i].load(Ordering::Acquire);
    }
    out
}

/// Copies the startup stub and kicks the CPU. The `Some` address is the
/// identity page the stub executes from; the caller clears execute once the
/// CPU has entered the higher half.
fn boot_one(cpu: usize, id: u64, stack: u64) -> Option<u64> {
    #[cfg(target_arch = "x86_64")]
    {
        let _ = cpu;
        let cr3: u64;
        // SAFETY: reading CR3 returns the physical address of the live page tables.
        unsafe {
            core::arch::asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags));
        }
        let entry = ap_main as *const () as u64;
        let page = crate::arch::trampoline::build(cr3, stack, entry).ok()?;
        let dest = crate::paging::kpa(crate::arch::trampoline::TRAMPOLINE) as *mut u8;
        // SAFETY: the page is reserved RAM, and only the boot CPU writes it
        // before the target CPU starts executing it.
        unsafe {
            core::ptr::copy_nonoverlapping(page.as_ptr(), dest, page.len());
        }
        let exec = crate::arch::trampoline::TRAMPOLINE;
        crate::paging::identity_execute(exec, true).ok()?;
        crate::arch::apic::start_ap(id as u8, crate::arch::trampoline::SIPI_VECTOR);
        Some(exec)
    }
    #[cfg(target_arch = "aarch64")]
    {
        let (image, data_off) = crate::arch::ap::image();
        let pa = crate::memory::alloc_raw_frame()?;
        let dest = crate::paging::kpa(pa) as *mut u8;
        // SAFETY: the frame was just allocated and is identity-reachable through
        // the direct map. The CPU will execute it with the MMU off, so the
        // physical address is the entry.
        unsafe {
            core::ptr::write_bytes(dest, 0, 4096);
            core::ptr::copy_nonoverlapping(image.as_ptr(), dest, image.len().min(4096));
            let data = dest.add(data_off) as *mut u64;
            data.write(crate::arch::ap::ttbr0());
            data.add(1).write(crate::arch::ap::ttbr1());
            data.add(2).write(crate::arch::ap::mair());
            data.add(3).write(crate::arch::ap::tcr());
            data.add(4).write(crate::arch::ap::sctlr());
            data.add(5).write(stack);
            data.add(6).write(ap_main as *const () as u64);
        }
        if crate::paging::identity_execute(pa, true).is_err() {
            return None;
        }
        if crate::arch::ap::cpu_on(id, pa, cpu as u64) != 0 {
            let _ = crate::paging::identity_execute(pa, false);
            return None;
        }
        Some(pa)
    }
}

/// Application-processor entry, in the higher half, on its own stack.
extern "C" fn ap_main() -> ! {
    let cpu = NEXT.load(Ordering::Acquire).min(MAX_CPUS - 1);
    #[cfg(target_arch = "x86_64")]
    {
        crate::arch::load_idt();
        crate::arch::init_cpu_gs(cpu);
        // The local APIC id reads as 0 until the APIC is enabled, which would
        // make every application processor look like the boot CPU.
        crate::arch::apic::enable_local_apic();
        APIC_ID[cpu].store(this_id(), Ordering::Release);
        // `syscall` is a per-CPU MSR. Without STAR/LSTAR the user `syscall`
        // instruction is undefined and the Weave is killed.
        let _ = crate::arch::init_user_mode();
    }
    #[cfg(target_arch = "aarch64")]
    {
        APIC_ID[cpu].store(this_id(), Ordering::Release);
        crate::arch::load_vectors();
        // Saving a Weave's SIMD state traps if this CPU still disables FP.
        crate::arch::fp_enable();
        crate::arch::gic::enable_this_cpu();
    }
    crate::arch::enable_interrupts();
    ONLINE.fetch_add(1, Ordering::Release);
    loop {
        crate::arch::wait_for_interrupt();
    }
}

/// Asks every other online CPU to invalidate `va`, and waits until they have
/// or the wait gives up. An offline CPU is not included.
pub fn shootdown(va: u64) -> Result<(), &'static str> {
    let me = cpu_index();
    let n = online();
    let mut need = 0u32;
    for cpu in 0..n {
        if cpu != me {
            need |= 1 << cpu;
        }
    }
    crate::arch::invalidate_page(va);
    if need == 0 {
        return Ok(());
    }
    SHOOT_ACK.store(0, Ordering::Release);
    SHOOT_HITS.store(0, Ordering::Release);
    SHOOT_VA.store(va, Ordering::Release);
    SHOOT_NEED.store(need, Ordering::Release);
    for cpu in 0..n {
        if cpu == me {
            continue;
        }
        send_shoot(cpu);
    }
    for _ in 0..50_000_000 {
        if SHOOT_ACK.load(Ordering::Acquire) & need == need {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err("TLB shootdown timed out")
}

/// Wakes `cpu` so it notices a Weave queued for it. Does not wait.
pub fn poke(cpu: usize) {
    if cpu == cpu_index() || cpu >= online() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        let id = APIC_ID[cpu].load(Ordering::Acquire);
        if id != u64::MAX {
            crate::arch::apic::send_ipi(id as u8, crate::arch::apic::VEC_RESCHED);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        crate::arch::gic::send_sgi(cpu, 2);
    }
}

fn send_shoot(cpu: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        let id = APIC_ID[cpu].load(Ordering::Acquire);
        if id != u64::MAX {
            crate::arch::apic::send_ipi(id as u8, crate::arch::apic::VEC_SHOOTDOWN);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        crate::arch::gic::send_sgi(cpu, 1);
    }
}

/// The shootdown interrupt. A test can ask the handler not to acknowledge, so
/// the sender observes the timeout instead of hanging.
pub fn on_shoot_ipi() {
    let va = SHOOT_VA.load(Ordering::Acquire);
    if va != 0 {
        crate::arch::invalidate_page(va);
    }
    SHOOT_HITS.fetch_add(1, Ordering::Release);
    if DROP_ACK.load(Ordering::Acquire) {
        return;
    }
    let bit = 1u32 << cpu_index();
    SHOOT_ACK.fetch_or(bit, Ordering::Release);
}

pub fn set_drop_ack(drop: bool) {
    DROP_ACK.store(drop, Ordering::Release);
}

pub fn shoot_hits() -> u32 {
    SHOOT_HITS.load(Ordering::Acquire)
}

/// Enabled CPUs the firmware described, including the boot CPU.
pub fn firmware_count() -> usize {
    FOUND_N
        .load(Ordering::Acquire)
        .saturating_add(1)
        .min(MAX_CPUS)
}

/// Boots every CPU the firmware named. A CPU that never answers is a failure,
/// and the wait inside [`start`] is bounded.
pub fn test_smp() -> Result<(), &'static str> {
    let n = start();
    let want = firmware_count();
    crate::kprintln!("smp: {n} online, firmware {want}");
    if want < 2 {
        return Err("firmware described fewer than two CPUs");
    }
    if n != want {
        return Err("not every firmware CPU came online");
    }
    Ok(())
}

/// One CPU returns at once. With others online, a dropped ack must time out
/// after the interrupt arrived, and a normal shootdown must be acknowledged
/// by every other CPU.
pub fn test_shoot() -> Result<(), &'static str> {
    if online() != 1 {
        return Err("shootdown started with more than the boot CPU");
    }
    shootdown(0x1000)?;
    let n = start();
    if n < 2 {
        return Err("shootdown needs another CPU");
    }
    set_drop_ack(true);
    if shootdown(0x1000).is_ok() {
        set_drop_ack(false);
        return Err("a dropped shootdown ack was treated as success");
    }
    if shoot_hits() == 0 {
        set_drop_ack(false);
        return Err("the shootdown interrupt never arrived");
    }
    set_drop_ack(false);
    shootdown(0x1000)?;
    if shoot_hits() < n as u32 - 1 {
        return Err("not every other CPU acknowledged the shootdown");
    }
    crate::kprintln!("shoot: {n} cpus, dropped ack timed out, then all acked");
    Ok(())
}
