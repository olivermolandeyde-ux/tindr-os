// SPDX-License-Identifier: Apache-2.0
//! AArch64: entry point, generic timer counter, idle.

use core::arch::{asm, global_asm};

mod exceptions;
pub mod gic;
mod mmu;

pub const NAME: &str = "AArch64";
/// The line at the bottom of the boot screen.
pub const CAPTION: &str = concat!("ZELQA ", env!("CARGO_PKG_VERSION"), " · AArch64");

// Entry from zelqa-boot: `x0` = &BootInfo (AAPCS64). Mask all exceptions, our own stack,
// a zero frame record so backtraces end here, then into Rust.
global_asm!(
    ".globl _start",
    "_start:",
    "msr daifset, #0xf",
    "adrp x9, {stack}",
    "add x9, x9, :lo12:{stack}",
    "mov x10, #{size}",
    "add sp, x9, x10",
    "mov x29, xzr",
    "mov x30, xzr",
    "bl {main}",
    "2: wfi",
    "b 2b",
    stack = sym crate::BOOT_STACK,
    size = const crate::BOOT_STACK_SIZE,
    main = sym crate::kernel_main,
);

/// AArch64 has no I/O port space: every device is memory mapped.
pub const HAS_IO_PORTS: bool = false;

/// There are no I/O ports on AArch64; firmware never describes an I/O-port UART here, and if a
/// table did, its output is dropped instead of touching anything.
///
/// # Safety
/// Always safe; `unsafe` only to match the x86-64 signature.
pub unsafe fn outb(_port: u16, _value: u8) {}

/// There are no old PC interrupts here.
pub fn route_isa_irq(_irq: u8) -> Option<u32> {
    None
}

/// See [`outb`]: reads as "transmitter empty" so a caller never spins.
///
/// # Safety
/// Always safe; `unsafe` only to match the x86-64 signature.
pub unsafe fn inb(_port: u16) -> u8 {
    0xff
}

/// Virtual counter (CNTVCT_EL0).
pub fn ticks() -> u64 {
    let v: u64;
    // SAFETY: reading the virtual counter has no side effects.
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack)) };
    v
}

/// Counter frequency (CNTFRQ_EL0), programmed by firmware.
pub fn ticks_per_second() -> u64 {
    let v: u64;
    // SAFETY: reading CNTFRQ_EL0 has no side effects.
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) v, options(nomem, nostack)) };
    v
}

/// Stops this CPU for good.
pub fn halt_forever() -> ! {
    loop {
        // SAFETY: exceptions are masked at entry; WFI parks the CPU.
        unsafe { asm!("msr daifset, #0xf", "wfi", options(nomem, nostack)) };
    }
}

/// Enables IRQs on this CPU (FIQ, SError and debug stay masked).
pub fn enable_interrupts() {
    // SAFETY: the GIC and the generic timer have been programmed; we are ready for IRQs.
    unsafe { asm!("msr daifclr, #2", options(nomem, nostack, preserves_flags)) };
}

/// Masks IRQs on this CPU and returns whether they were enabled before.
pub fn irq_save() -> bool {
    let daif: u64;
    // SAFETY: reading DAIF and setting the I bit only delays interrupts.
    unsafe {
        asm!("mrs {0}, daif", "msr daifset, #2", out(reg) daif, options(nomem, nostack, preserves_flags))
    };
    daif & (1 << 7) == 0
}

/// Undoes [`irq_save`]: unmasks IRQs only if they were enabled before.
pub fn irq_restore(was_enabled: bool) {
    if was_enabled {
        enable_interrupts();
    }
}

/// Parks the CPU until the next interrupt (then returns with IRQs enabled).
/// Callers may enter with IRQs masked: WFI wakes on a pending IRQ even when
/// PSTATE.I is set, and IRQs are unmasked after WFI so the pending interrupt
/// is taken instead of being consumed before the halt.
pub fn wait_for_interrupt() {
    // SAFETY: WFI is a wake-up event for a pending physical IRQ regardless of
    // PSTATE.I; unmasking only afterwards cannot skip the halt.
    unsafe {
        asm!(
            "dsb sy",
            "wfi",
            "msr daifclr, #2",
            "isb",
            options(nomem, nostack)
        )
    };
}

/// Install an identity map covering all of RAM, so every conventional frame is writable (D27).
///
/// # Safety
/// See [`mmu::switch_to_identity_map`].
pub unsafe fn switch_to_identity_map(
    uart_mmio: Option<u64>,
    ram: impl Iterator<Item = (u64, u64)>,
    framebuffer: (u64, u64),
) -> Result<(), &'static str> {
    // SAFETY: forwarded to `mmu::switch_to_identity_map`, which documents the contract.
    unsafe { mmu::switch_to_identity_map(uart_mmio, ram, framebuffer) }
}

/// Installs the exception vector table (D30).
///
/// # Safety
/// See [`exceptions::init_exceptions`].
pub unsafe fn init_exceptions() {
    // SAFETY: forwarded.
    unsafe { exceptions::init_exceptions() }
}

/// Switches TTBR0 to the kernel's own tables.
///
/// # Safety
/// See [`exceptions::activate_own_tables`].
pub unsafe fn activate_own_tables(low: u64, high: u64) -> Result<(), &'static str> {
    // SAFETY: forwarded to `exceptions::activate_own_tables`, which documents the contract.
    unsafe { exceptions::activate_own_tables(low, high) }
}

/// Jumps to the high alias and continues on a fresh stack. The old frames are abandoned,
/// so no boot-stack word is rewritten (D65).
///
/// # Safety
/// Both aliases of the kernel and the boot stack are mapped. Interrupts are masked.
/// `stack_end` is the low address one past the boot stack.
pub unsafe fn enter_higher_half(stack_end: u64) -> ! {
    let off = zelqa_paging::DIRECT_OFFSET;
    let top = (stack_end + off) & !0xF;
    // SAFETY: the high alias of the next instruction is mapped. SP becomes the high
    // top of the boot stack; `boot_high` does not return here.
    unsafe {
        core::arch::asm!(
            "adr x9, 2f",
            "add x9, x9, x10",
            "mov sp, x11",
            "br x9",
            "2:",
            "bl {cont}",
            "udf #0",
            in("x10") off,
            in("x11") top,
            cont = sym crate::boot_high,
            options(noreturn),
        );
    }
}

/// Loads `root` into TTBR0_EL1 and invalidates the TLB. TTBR1 (the kernel) stays.
///
/// User translations are not global, but the kernel's low identity map is, so a full
/// EL1 invalidation is required. The direct map in TTBR1 is refilled on the next access.
///
/// The ISB between the two is essential: until it, the core may still walk the old
/// tables, and an entry fetched after the invalidation outlives the switch. The next
/// Task then runs on a page of the last one. QEMU's emulation never does that.
pub fn switch_address_space(root: u64) {
    // SAFETY: `root` is a TTBR0 the caller built. We are at EL1 after the boot drop.
    unsafe {
        core::arch::asm!(
            "dsb ishst",
            "msr ttbr0_el1, {root}",
            "isb",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            root = in(reg) root,
            options(nostack),
        );
    }
}

pub use exceptions::{
    BootCtx, build_kernel_frame, build_user_frame, capture_boot_and_enter, frame_pc, frame_user_df,
    init_user_mode, kernel_df_clear, probe_exec, probe_read, probe_write,
    raise_exception_fault_test, raise_exception_screen_test, read_user_sp, resume_boot,
    set_kernel_stack, set_syscall_result, set_user_sp, syscall_arg3, syscall_args, user_copy,
    user_data_protection, user_exec_protection, vectors_are_distinct,
};

/// Saved SIMD state. The kernel is soft-float and only touches these registers here (D61).
#[repr(C, align(16))]
pub struct FpState {
    bytes: [u8; 544],
}

impl FpState {
    pub const fn zero() -> Self {
        Self { bytes: [0; 544] }
    }

    pub fn fresh() -> Self {
        Self::zero()
    }

    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.bytes.as_mut_ptr()
    }
}

/// Allows FP/SIMD at EL0 and EL1 so user code and the switch path do not trap.
pub fn fp_enable() {
    // SAFETY: CPACR_EL1.FPEN = 0b11. We are at EL1 after the boot drop.
    unsafe {
        core::arch::asm!(
            "mrs {t}, cpacr_el1",
            "orr {t}, {t}, {fpen}",
            "msr cpacr_el1, {t}",
            "isb",
            fpen = const 3u64 << 20,
            t = out(reg) _,
            options(nostack),
        );
    }
}

/// Saves q0–q31, FPSR and FPCR.
///
/// The encodings are raw `.inst` words because this kernel is built soft-float, so the
/// assembler rejects `q` registers. The words are `stp qN, qN+1, [x10, #off]` and the
/// FPSR/FPCR stores, with the pointer in x10.
pub fn fp_save(area: *mut u8) {
    // SAFETY: `area` is 544 bytes and 16-aligned. The compiler does not allocate SIMD
    // registers (soft-float). x10 holds `area`; x11 and x12 are scratch.
    unsafe {
        core::arch::asm!(
            ".inst 0xad000540",
            ".inst 0xad010d42",
            ".inst 0xad021544",
            ".inst 0xad031d46",
            ".inst 0xad042548",
            ".inst 0xad052d4a",
            ".inst 0xad06354c",
            ".inst 0xad073d4e",
            ".inst 0xad084550",
            ".inst 0xad094d52",
            ".inst 0xad0a5554",
            ".inst 0xad0b5d56",
            ".inst 0xad0c6558",
            ".inst 0xad0d6d5a",
            ".inst 0xad0e755c",
            ".inst 0xad0f7d5e",
            ".inst 0xd53b442b",
            ".inst 0xd53b440c",
            ".inst 0xf901014b",
            ".inst 0xf901054c",
            in("x10") area,
            out("x11") _,
            out("x12") _,
            options(nostack),
        );
    }
}

/// Restores q0–q31, FPSR and FPCR. See [`fp_save`] for why the words are raw.
pub fn fp_restore(area: *const u8) {
    // SAFETY: `area` was written by [`fp_save`] or is zero. x10 is the pointer.
    unsafe {
        core::arch::asm!(
            ".inst 0xad400540",
            ".inst 0xad410d42",
            ".inst 0xad421544",
            ".inst 0xad431d46",
            ".inst 0xad442548",
            ".inst 0xad452d4a",
            ".inst 0xad46354c",
            ".inst 0xad473d4e",
            ".inst 0xad484550",
            ".inst 0xad494d52",
            ".inst 0xad4a5554",
            ".inst 0xad4b5d56",
            ".inst 0xad4c6558",
            ".inst 0xad4d6d5a",
            ".inst 0xad4e755c",
            ".inst 0xad4f7d5e",
            ".inst 0xf941014b",
            ".inst 0xf941054c",
            ".inst 0xd51b442b",
            ".inst 0xd51b440c",
            in("x10") area,
            out("x11") _,
            out("x12") _,
            options(nostack),
        );
    }
}

/// The current kernel stack pointer (SP_EL1 while a user Weave is current).
pub fn kernel_sp() -> u64 {
    let sp: u64;
    // SAFETY: reading SP has no side effects. In the exception handler this is SP_EL1.
    unsafe {
        core::arch::asm!("mov {sp}, sp", sp = out(reg) sp, options(nomem, nostack, preserves_flags));
    }
    sp
}

/// Reads this CPU's index from TPIDR_EL1.
pub fn cpu_index() -> usize {
    if !crate::smp::ready() {
        return 0;
    }
    let v: u64;
    // SAFETY: reading TPIDR_EL1 has no side effects.
    unsafe { asm!("mrs {v}, tpidr_el1", v = out(reg) v, options(nomem, nostack)) };
    v as usize
}

/// Stores `cpu` in TPIDR_EL1.
pub fn set_current_cpu(cpu: usize) {
    // SAFETY: TPIDR_EL1 is ours to use for per-CPU state at EL1.
    unsafe { asm!("msr tpidr_el1, {}", in(reg) cpu as u64, options(nomem, nostack)) };
}

/// This CPU's MPIDR_EL1.
pub fn mpidr() -> u64 {
    let v: u64;
    // SAFETY: reading MPIDR_EL1 has no side effects.
    unsafe { asm!("mrs {v}, mpidr_el1", v = out(reg) v, options(nomem, nostack)) };
    v
}

/// Sends SGI `vector` to `cpu`.
pub fn send_ipi(cpu: usize, vector: u8) {
    gic::send_ipi(cpu, vector);
}

fn read_sysreg(op: &'static str) -> u64 {
    let v: u64;
    // SAFETY: reading an EL1 system register has no side effects.
    unsafe {
        match op {
            "tcr" => asm!("mrs {v}, tcr_el1", v = out(reg) v, options(nomem, nostack)),
            "mair" => asm!("mrs {v}, mair_el1", v = out(reg) v, options(nomem, nostack)),
            _ => v = 0,
        }
    }
    v
}

unsafe fn psci_cpu_on(mpidr: u64, entry: u64, context: u64) -> i64 {
    let ret: i64;
    if crate::smp::psci_uses_smc() {
        // SAFETY: PSCI CPU_ON through the SMC conduit named by the device tree.
        unsafe {
            asm!(
                "smc #0",
                inout("x0") 0xC400_0003u64 => ret,
                in("x1") mpidr,
                in("x2") entry,
                in("x3") context,
                options(nostack),
            );
        }
    } else {
        // SAFETY: PSCI CPU_ON through the HVC conduit (QEMU virt default).
        unsafe {
            asm!(
                "hvc #0",
                inout("x0") 0xC400_0003u64 => ret,
                in("x1") mpidr,
                in("x2") entry,
                in("x3") context,
                options(nostack),
            );
        }
    }
    ret
}

/// Copies the AP trampoline into low memory and starts `cpu` with PSCI CPU_ON.
pub fn bring_up_ap(cpu: usize, hw_id: u64) -> Result<(), &'static str> {
    if cpu == 0 || cpu >= crate::smp::MAX_CPUS {
        return Err("invalid application CPU index");
    }
    let stack = crate::weave::idle_stack_top(cpu);
    if stack == 0 {
        return Err("no idle stack for the application CPU");
    }
    let (_ttbr0, ttbr1) = crate::paging::kernel_roots();
    let tcr = read_sysreg("tcr");
    let mair = read_sysreg("mair");
    let frame = crate::memory::alloc_raw_frame().ok_or("no frame for the AP trampoline")?;
    let root = build_identity_root(frame)?;
    let page = crate::paging::kpa(frame) as *mut u8;
    // SAFETY: the trampoline frame is ours and mapped through the direct map.
    unsafe {
        core::ptr::write_bytes(page, 0, 4096);
        let src = smp_trampoline_start as *const () as *const u8;
        let len = (smp_trampoline_end as *const () as usize) - (src as usize);
        if len > 0x700 {
            return Err("AP trampoline is too large");
        }
        core::ptr::copy_nonoverlapping(src, page, len);
        let mb = crate::paging::kpa(frame + crate::smp::MAILBOX_OFF) as *mut u64;
        mb.add(0).write_volatile(root);
        mb.add(1).write_volatile(ttbr1);
        mb.add(2).write_volatile(tcr);
        mb.add(3).write_volatile(mair);
        mb.add(4).write_volatile(stack);
        mb.add(5).write_volatile(ap_entry as *const () as u64);
        // The AP starts with its caches off: write the page back to memory itself.
        let mut a = page as usize;
        while a < page as usize + 4096 {
            asm!("dc cvac, {}", in(reg) a, options(nostack));
            a += 64;
        }
        asm!("dsb sy", "ic ialluis", "dsb ish", "isb", options(nostack));
    }
    // SAFETY: PSCI CPU_ON is the firmware call that starts an application CPU.
    let ret = unsafe { psci_cpu_on(hw_id, frame, cpu as u64) };
    if ret != 0 {
        return Err("PSCI CPU_ON failed");
    }
    let start = crate::time::now();
    while !crate::smp::is_online(cpu) {
        if crate::time::now().saturating_sub(start) > 1_000_000_000 {
            return Err("application CPU did not come online");
        }
        core::hint::spin_loop();
    }
    Ok(())
}

/// Builds a four-level identity map for one 4K page: the AP trampoline frame.
fn build_identity_root(pa: u64) -> Result<u64, &'static str> {
    let l0 = crate::memory::alloc_raw_frame().ok_or("no frame for AP page tables")?;
    let l1 = crate::memory::alloc_raw_frame().ok_or("no frame for AP page tables")?;
    let l2 = crate::memory::alloc_raw_frame().ok_or("no frame for AP page tables")?;
    let l3 = crate::memory::alloc_raw_frame().ok_or("no frame for AP page tables")?;
    for p in [l0, l1, l2, l3] {
        // SAFETY: each frame is freshly allocated and mapped in the direct map.
        unsafe { core::ptr::write_bytes(crate::paging::kpa(p) as *mut u8, 0, 4096) };
    }
    let table = 0b11u64;
    let put = |slot: u64, value: u64| {
        // SAFETY: slot points inside one of the freshly allocated table frames.
        unsafe { (crate::paging::kpa(slot) as *mut u64).write_volatile(value) };
    };
    let i0 = (pa >> 39) & 0x1ff;
    let i1 = (pa >> 30) & 0x1ff;
    let i2 = (pa >> 21) & 0x1ff;
    let i3 = (pa >> 12) & 0x1ff;
    put(l0 + i0 * 8, l1 | table);
    put(l1 + i1 * 8, l2 | table);
    put(l2 + i2 * 8, l3 | table);
    // 4K page: valid, attr 0 normal, EL1 RW, inner shareable, AF, UXN.
    let leaf = pa | 0b11 | (1 << 10) | (3 << 8) | (1 << 54);
    put(l3 + i3 * 8, leaf);
    Ok(l0)
}

extern "C" fn ap_entry(cpu: usize) -> ! {
    crate::smp::set_current_cpu(cpu);
    crate::paging::switch_to_kernel_low();
    // SAFETY: this CPU's vector table and per-CPU state are exclusive to it.
    unsafe { exceptions::init_exceptions() };
    fp_enable();
    let _ = exceptions::enable_pan();
    if let Err(why) = gic::init_ap(cpu) {
        crate::log::serial_line(format_args!("cpu {cpu}: GIC init failed ({why})"));
        halt_forever();
    }
    crate::smp::mark_online(cpu);
    enable_interrupts();
    crate::weave::ap_idle_loop()
}

unsafe extern "C" {
    fn smp_trampoline_start();
    fn smp_trampoline_end();
}

global_asm!(
    ".section .rodata.smp_trampoline, \"ax\", @progbits",
    ".globl smp_trampoline_start",
    ".globl smp_trampoline_end",
    "smp_trampoline_start:",
    "mov x19, x0",
    "adr x2, smp_trampoline_start",
    "add x2, x2, #0x800",
    "ldr x0, [x2, #0]",
    "msr ttbr0_el1, x0",
    "ldr x0, [x2, #8]",
    "msr ttbr1_el1, x0",
    "ldr x0, [x2, #16]",
    "msr tcr_el1, x0",
    "ldr x0, [x2, #24]",
    "msr mair_el1, x0",
    "isb",
    "tlbi vmalle1",
    "dsb ish",
    "isb",
    "mrs x0, sctlr_el1",
    "orr x0, x0, #(1 << 0)",
    "orr x0, x0, #(1 << 2)",
    "orr x0, x0, #(1 << 12)",
    "bic x0, x0, #(1 << 1)",
    "msr sctlr_el1, x0",
    "isb",
    "ldr x0, [x2, #32]",
    "mov sp, x0",
    "ldr x1, [x2, #40]",
    "mov x0, x19",
    "br x1",
    "smp_trampoline_end:",
);

/// Starts the per-CPU 1 kHz timer on an application CPU (M5 SMP tests).
pub fn start_ap_timer() {
    let _ = gic::start_ap_timer(crate::smp::current_cpu());
}

/// Stops this CPU's periodic timer (tickless idle).
pub fn timer_stop() {
    gic::timer_stop();
}

/// Arms one one-shot timer interrupt `delta_ns` from now on this CPU.
pub fn timer_arm_deadline(delta_ns: u64) {
    gic::timer_arm_deadline(delta_ns);
}

/// Restarts this CPU's periodic 1 kHz tick.
pub fn timer_resume_periodic() {
    gic::timer_resume_periodic();
}

/// Makes `len` bytes of code just written at `va` visible to instruction fetch on every
/// CPU, whatever address they run at.
pub fn sync_code(va: u64, len: usize) {
    let ctr: u64;
    // SAFETY: reading CTR_EL0 has no side effects.
    unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
    let line = 4u64 << ((ctr >> 16) & 0xf);
    let end = va + len as u64;
    let mut a = va & !(line - 1);
    while a < end {
        // SAFETY: the caller wrote these bytes; cleaning a line only writes it back.
        unsafe { asm!("dc cvau, {}", in(reg) a, options(nostack)) };
        a += line;
    }
    // SAFETY: barriers and an instruction cache invalidation change no data.
    unsafe { asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack)) };
}

/// Full memory barrier, used before a futex wake so the user's store is visible.
pub fn memory_barrier() {
    // SAFETY: dsb ish only waits for prior memory accesses to be visible.
    unsafe { core::arch::asm!("dsb ish", options(nostack)) };
}

/// Flushes the TLB for one page.
pub fn invalidate_page(_va: u64) {
    let el = mmu::current_el();
    // SAFETY: a full TLB invalidate at the current EL; the next access refills from our tables.
    unsafe {
        if el == 2 {
            core::arch::asm!(
                "dsb ishst",
                "tlbi alle2",
                "dsb ish",
                "isb",
                options(nostack),
            );
        } else {
            core::arch::asm!(
                "dsb ishst",
                "tlbi vmalle1",
                "dsb ish",
                "isb",
                options(nostack),
            );
        }
    }
}

/// Drops every TLB entry at the current exception level.
pub fn flush_tlb() {
    invalidate_page(0);
}

/// Routes a PCI INTx GSI to the GIC as a level-triggered SPI.
pub fn route_pci_irq(gsi: u32) -> bool {
    gic::route_pci_irq(gsi)
}
