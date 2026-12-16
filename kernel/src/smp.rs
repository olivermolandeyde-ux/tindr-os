// SPDX-License-Identifier: Apache-2.0
//! Secondary CPUs, TLB shootdown, and the CPU index (M5, D76).

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const MAX_CPUS: usize = tindr_sched::MAX_CPUS;

static ONLINE: AtomicUsize = AtomicUsize::new(1);
static BOOTED: AtomicBool = AtomicBool::new(false);
static APIC_ID: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];
static FOUND: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];
static FOUND_N: AtomicUsize = AtomicUsize::new(0);
static OPEN: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static NEED_FLUSH: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
/// One publisher at a time. The handler does not take this; it only reads the
/// generation, so a late ack cannot satisfy the next shootdown (D78).
static SHOOT_GATE: AtomicBool = AtomicBool::new(false);
static SHOOT_GEN: AtomicU32 = AtomicU32::new(0);
static SHOOT_PUB: AtomicU32 = AtomicU32::new(0);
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

/// Firmware id recorded for `cpu`, or `u64::MAX` when that CPU is not up.
#[cfg(target_arch = "aarch64")]
pub fn cpu_mpidr(cpu: usize) -> u64 {
    APIC_ID
        .get(cpu)
        .map(|id| id.load(Ordering::Acquire))
        .unwrap_or(u64::MAX)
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
        OPEN[cpu].store(true, Ordering::Release);
        crate::kprintln!("smp: starting cpu {cpu} id {id:#x}");
        let before = ONLINE.load(Ordering::Acquire);
        let Some(exec) = boot_one(cpu, id, stack) else {
            OPEN[cpu].store(false, Ordering::Release);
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
        if !up {
            // A late entry reads this and halts instead of claiming a later index.
            OPEN[cpu].store(false, Ordering::Release);
            for _ in 0..100_000 {
                if ONLINE.load(Ordering::Acquire) > before {
                    up = true;
                    break;
                }
                core::hint::spin_loop();
            }
        }
        if up {
            crate::kprintln!("smp: cpu {cpu} online");
            let _ = crate::paging::identity_execute(exec, false);
            let _ = shootdown(exec);
        } else {
            // Leave the stub executable. Clearing it now could fault an AP that
            // is still fetching it; the slot is closed so it will not join.
            crate::kprintln!("smp: cpu {cpu} timed out");
        }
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
        let cr3: u64;
        // SAFETY: reading CR3 returns the physical address of the live page tables.
        unsafe {
            core::arch::asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags));
        }
        let entry = ap_main as *const () as u64;
        let exec = 0x8000 + (cpu as u64 - 1) * 0x1000;
        let page = crate::arch::trampoline::build(exec, cr3, stack, entry, cpu as u64).ok()?;
        let dest = crate::paging::kpa(exec) as *mut u8;
        // SAFETY: the page is reserved RAM, and only the boot CPU writes it
        // before the target CPU starts executing it. Each CPU has its own page,
        // so a late start cannot be retargeted by the next attempt.
        unsafe {
            core::ptr::copy_nonoverlapping(page.as_ptr(), dest, page.len());
        }
        crate::paging::identity_execute(exec, true).ok()?;
        crate::arch::apic::start_ap(id as u8, (exec / 4096) as u8);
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
            data.add(7).write(cpu as u64);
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

/// Application-processor entry. `cpu` is baked into that CPU's own stub.
extern "C" fn ap_main(cpu: u64) -> ! {
    let cpu = cpu as usize;
    if cpu == 0 || cpu >= MAX_CPUS || !OPEN[cpu].load(Ordering::Acquire) {
        park();
    }
    #[cfg(target_arch = "x86_64")]
    {
        crate::arch::load_idt();
        crate::arch::init_cpu_gs(cpu);
        // The local APIC id reads as 0 until the APIC is enabled.
        crate::arch::apic::enable_local_apic();
    }
    if !claim(cpu) {
        park();
    }
    #[cfg(target_arch = "x86_64")]
    {
        // `syscall` is a per-CPU MSR. Without STAR/LSTAR it is undefined.
        let _ = crate::arch::init_user_mode();
    }
    #[cfg(target_arch = "aarch64")]
    {
        crate::arch::load_vectors();
        crate::arch::fp_enable();
        crate::arch::gic::enable_this_cpu();
    }
    crate::paging::note_boot_space();
    crate::arch::enable_interrupts();
    ONLINE.fetch_add(1, Ordering::Release);
    loop {
        crate::arch::wait_for_interrupt();
    }
}

fn claim(cpu: usize) -> bool {
    if !OPEN[cpu].load(Ordering::Acquire) {
        return false;
    }
    if APIC_ID[cpu]
        .compare_exchange(u64::MAX, this_id(), Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    if !OPEN[cpu].load(Ordering::Acquire) {
        APIC_ID[cpu].store(u64::MAX, Ordering::Release);
        return false;
    }
    true
}

fn park() -> ! {
    let _ = crate::arch::irq_save();
    loop {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: interrupts are masked; hlt waits for a non-maskable event only.
        unsafe {
            core::arch::asm!("hlt", options(nomem, nostack, preserves_flags));
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: interrupts are masked; wfi waits without taking an IRQ.
        unsafe {
            core::arch::asm!("wfi", options(nomem, nostack, preserves_flags));
        }
    }
}

/// Asks every other online CPU to invalidate `va`, and waits until they have
/// or the wait gives up. An offline CPU is not included. This CPU invalidates
/// locally before asking the others.
pub fn shootdown(va: u64) -> Result<(), &'static str> {
    crate::arch::invalidate_page(va);
    let me = cpu_index();
    let n = online();
    let mut mask = 0u32;
    for cpu in 0..n {
        if cpu != me {
            mask |= 1 << cpu;
        }
    }
    if mask == 0 {
        return Ok(());
    }
    shootdown_mask(va, mask)
}

/// Invalidates `va` on every CPU in `mask` (bits are CPU indexes). A CPU that
/// does not answer is marked to flush its whole TLB before it runs user code
/// again, and its late ack cannot complete a later shootdown (D78).
pub fn shootdown_mask(va: u64, mask: u32) -> Result<(), &'static str> {
    if mask == 0 {
        return Ok(());
    }
    while SHOOT_GATE
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    let epoch = SHOOT_GEN
        .fetch_add(1, Ordering::Relaxed)
        .wrapping_add(1)
        .max(1);
    SHOOT_VA.store(va, Ordering::Relaxed);
    SHOOT_ACK.store(0, Ordering::Relaxed);
    SHOOT_HITS.store(0, Ordering::Relaxed);
    SHOOT_NEED.store(mask, Ordering::Relaxed);
    SHOOT_PUB.store(epoch, Ordering::Release);
    for cpu in 0..MAX_CPUS {
        if mask & (1 << cpu) != 0 {
            send_shoot(cpu);
        }
    }
    let mut ok = false;
    for _ in 0..50_000_000 {
        if SHOOT_ACK.load(Ordering::Acquire) & mask == mask {
            ok = true;
            break;
        }
        core::hint::spin_loop();
    }
    if !ok {
        let missing = mask & !SHOOT_ACK.load(Ordering::Acquire);
        for (cpu, flag) in NEED_FLUSH.iter().enumerate() {
            if missing & (1 << cpu) != 0 {
                flag.store(true, Ordering::Release);
            }
        }
    }
    SHOOT_PUB.store(0, Ordering::Release);
    SHOOT_GATE.store(false, Ordering::Release);
    if ok {
        Ok(())
    } else {
        Err("TLB shootdown timed out")
    }
}

/// Clears and reports a pending full flush for `cpu`.
pub fn take_flush(cpu: usize) -> bool {
    NEED_FLUSH
        .get(cpu)
        .is_some_and(|f| f.swap(false, Ordering::AcqRel))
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
    let epoch = SHOOT_PUB.load(Ordering::Acquire);
    if epoch == 0 {
        return;
    }
    let va = SHOOT_VA.load(Ordering::Acquire);
    if SHOOT_PUB.load(Ordering::Acquire) != epoch {
        return;
    }
    if va != 0 {
        crate::arch::invalidate_page(va);
    }
    if SHOOT_PUB.load(Ordering::Acquire) != epoch {
        return;
    }
    SHOOT_HITS.fetch_add(1, Ordering::Release);
    if DROP_ACK.load(Ordering::Acquire) {
        return;
    }
    let bit = 1u32 << cpu_index();
    if SHOOT_NEED.load(Ordering::Acquire) & bit != 0 && SHOOT_PUB.load(Ordering::Acquire) == epoch {
        SHOOT_ACK.fetch_or(bit, Ordering::Release);
    }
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
