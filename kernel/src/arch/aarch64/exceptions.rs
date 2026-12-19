// SPDX-License-Identifier: Apache-2.0
//! AArch64 VBAR vector table and the memory-fault probes (D30).

use super::mmu;
use crate::trap::{self, Fault};
use core::arch::asm;
use zelqa_gfx::scenes::{ExceptionInfo, Reg};

const EC_IABT_LOWER: u64 = 0x20;
const EC_IABT_SAME: u64 = 0x21;
const EC_DABT_LOWER: u64 = 0x24;
const EC_DABT_SAME: u64 = 0x25;

core::arch::global_asm!(
    ".macro SYNC_SLOT off",
    ".align 7",
    "sub sp, sp, #{frame}",
    "stp x0, x1, [sp, #0]",
    "mov x0, \\off",
    "b aarch64_sync_save",
    ".endm",
    ".macro IRQ_SLOT off",
    ".align 7",
    "sub sp, sp, #{frame}",
    "stp x0, x1, [sp, #0]",
    "mov x0, \\off",
    "b aarch64_irq_save",
    ".endm",
    ".macro FIQ_SLOT off",
    ".align 7",
    "sub sp, sp, #{frame}",
    "stp x0, x1, [sp, #0]",
    "mov x0, \\off",
    "b aarch64_fiq_entry",
    ".endm",
    ".macro ERR_SLOT off",
    ".align 7",
    "sub sp, sp, #{frame}",
    "stp x0, x1, [sp, #0]",
    "mov x0, \\off",
    "b aarch64_serr_entry",
    ".endm",
    ".align 11",
    ".globl exception_vectors",
    "exception_vectors:",
    // Current EL, SP0
    "SYNC_SLOT 0x000",
    "IRQ_SLOT  0x080",
    "FIQ_SLOT  0x100",
    "ERR_SLOT  0x180",
    // Current EL, SPx
    "SYNC_SLOT 0x200",
    "IRQ_SLOT  0x280",
    "FIQ_SLOT  0x300",
    "ERR_SLOT  0x380",
    // Lower EL, AArch64
    "SYNC_SLOT 0x400",
    "IRQ_SLOT  0x480",
    "FIQ_SLOT  0x500",
    "ERR_SLOT  0x580",
    // Lower EL, AArch32
    "SYNC_SLOT 0x600",
    "IRQ_SLOT  0x680",
    "FIQ_SLOT  0x700",
    "ERR_SLOT  0x780",
    "aarch64_fiq_entry:",
    "b aarch64_async_save",
    "aarch64_serr_entry:",
    "b aarch64_async_save",
    "aarch64_irq_save:",
    "stp x2, x3, [sp, #16]",
    "stp x4, x5, [sp, #32]",
    "stp x6, x7, [sp, #48]",
    "stp x8, x9, [sp, #64]",
    "stp x10, x11, [sp, #80]",
    "stp x12, x13, [sp, #96]",
    "stp x14, x15, [sp, #112]",
    "stp x16, x17, [sp, #128]",
    "stp x18, x19, [sp, #144]",
    "stp x20, x21, [sp, #160]",
    "stp x22, x23, [sp, #176]",
    "stp x24, x25, [sp, #192]",
    "stp x26, x27, [sp, #208]",
    "stp x28, x29, [sp, #224]",
    "str x30, [sp, #240]",
    "str x0, [sp, #280]",
    "mrs x1, elr_el1",
    "mrs x2, spsr_el1",
    "str x1, [sp, #248]",
    "str x2, [sp, #256]",
    "mov x0, sp",
    "bl {irq_handler}",
    "mov sp, x0",
    "b exception_return",
    "aarch64_async_save:",
    "stp x2, x3, [sp, #16]",
    "stp x4, x5, [sp, #32]",
    "stp x6, x7, [sp, #48]",
    "stp x8, x9, [sp, #64]",
    "stp x10, x11, [sp, #80]",
    "stp x12, x13, [sp, #96]",
    "stp x14, x15, [sp, #112]",
    "stp x16, x17, [sp, #128]",
    "stp x18, x19, [sp, #144]",
    "stp x20, x21, [sp, #160]",
    "stp x22, x23, [sp, #176]",
    "stp x24, x25, [sp, #192]",
    "stp x26, x27, [sp, #208]",
    "stp x28, x29, [sp, #224]",
    "str x30, [sp, #240]",
    "str x0, [sp, #280]",
    "mrs x1, elr_el1",
    "mrs x2, spsr_el1",
    "str x1, [sp, #248]",
    "str x2, [sp, #256]",
    "mov x0, sp",
    "bl {async_handler}",
    "mov sp, x0",
    ".globl exception_return",
    "exception_return:",
    "ldr x1, [sp, #248]",
    "ldr x2, [sp, #256]",
    "msr elr_el1, x1",
    "msr spsr_el1, x2",
    "ldp x0, x1, [sp, #0]",
    "ldp x2, x3, [sp, #16]",
    "ldp x4, x5, [sp, #32]",
    "ldp x6, x7, [sp, #48]",
    "ldp x8, x9, [sp, #64]",
    "ldp x10, x11, [sp, #80]",
    "ldp x12, x13, [sp, #96]",
    "ldp x14, x15, [sp, #112]",
    "ldp x16, x17, [sp, #128]",
    "ldp x18, x19, [sp, #144]",
    "ldp x20, x21, [sp, #160]",
    "ldp x22, x23, [sp, #176]",
    "ldp x24, x25, [sp, #192]",
    "ldp x26, x27, [sp, #208]",
    "ldp x28, x29, [sp, #224]",
    "ldr x30, [sp, #240]",
    "add sp, sp, #{frame}",
    "eret",
    "aarch64_sync_save:",
    "stp x2, x3, [sp, #16]",
    "stp x4, x5, [sp, #32]",
    "stp x6, x7, [sp, #48]",
    "stp x8, x9, [sp, #64]",
    "stp x10, x11, [sp, #80]",
    "stp x12, x13, [sp, #96]",
    "stp x14, x15, [sp, #112]",
    "stp x16, x17, [sp, #128]",
    "stp x18, x19, [sp, #144]",
    "stp x20, x21, [sp, #160]",
    "stp x22, x23, [sp, #176]",
    "stp x24, x25, [sp, #192]",
    "stp x26, x27, [sp, #208]",
    "stp x28, x29, [sp, #224]",
    "str x30, [sp, #240]",
    "str x0, [sp, #280]",
    "mrs x0, CurrentEL",
    "lsr x0, x0, #2",
    "and x0, x0, #3",
    "cmp x0, #2",
    "b.eq 1f",
    "mrs x1, elr_el1",
    "mrs x2, spsr_el1",
    "mrs x3, esr_el1",
    "mrs x4, far_el1",
    "b 2f",
    "1:",
    "mrs x1, elr_el2",
    "mrs x2, spsr_el2",
    "mrs x3, esr_el2",
    "mrs x4, far_el2",
    "2:",
    "str x1, [sp, #248]",
    "str x2, [sp, #256]",
    "str x3, [sp, #264]",
    "str x4, [sp, #272]",
    "mov x0, sp",
    "bl {handler}",
    "mov sp, x0",
    "ldr x1, [sp, #248]",
    "ldr x2, [sp, #256]",
    "mrs x0, CurrentEL",
    "lsr x0, x0, #2",
    "and x0, x0, #3",
    "cmp x0, #2",
    "b.eq 3f",
    "msr elr_el1, x1",
    "msr spsr_el1, x2",
    "b 4f",
    "3:",
    "msr elr_el2, x1",
    "msr spsr_el2, x2",
    "4:",
    "ldp x0, x1, [sp, #0]",
    "ldp x2, x3, [sp, #16]",
    "ldp x4, x5, [sp, #32]",
    "ldp x6, x7, [sp, #48]",
    "ldp x8, x9, [sp, #64]",
    "ldp x10, x11, [sp, #80]",
    "ldp x12, x13, [sp, #96]",
    "ldp x14, x15, [sp, #112]",
    "ldp x16, x17, [sp, #128]",
    "ldp x18, x19, [sp, #144]",
    "ldp x20, x21, [sp, #160]",
    "ldp x22, x23, [sp, #176]",
    "ldp x24, x25, [sp, #192]",
    "ldp x26, x27, [sp, #208]",
    "ldp x28, x29, [sp, #224]",
    "ldr x30, [sp, #240]",
    "add sp, sp, #{frame}",
    "eret",
    frame = const FRAME,
    handler = sym sync_handler,
    irq_handler = sym irq_handler,
    async_handler = sym async_handler,
);

/// Bytes reserved for the software-saved frame on the stack. Must be a multiple
/// of 16 (AAPCS64): `sync_handler` and everything it calls, including the font
/// rasteriser, assume a 16-byte-aligned SP. The live fields occupy all 288 bytes
/// and must stay at the offsets used by the vector entry (`vector` is at 280).
const FRAME: usize = 288;
const _: () = assert!(FRAME.is_multiple_of(16));
const _: () = assert!(core::mem::size_of::<TrapFrame>() == FRAME);

#[repr(C)]
struct TrapFrame {
    pub x: [u64; 31], // x0..x30
    pub elr: u64,
    pub spsr: u64,
    pub esr: u64,
    pub far: u64,
    /// VBAR offset of the slot that was taken (0x000, 0x200, …).
    pub vector: u64,
}

extern "C" fn async_handler(frame: &mut TrapFrame) -> *mut TrapFrame {
    let fiq = frame.vector & 0x180 == 0x100;
    let from_user = frame.spsr & 0xF == 0;
    if from_user && crate::weave::running() {
        let why = if fiq { "fiq" } else { "serror" };
        return crate::weave::kill_current(frame as *mut TrapFrame as *mut u8, why, 0)
            as *mut TrapFrame;
    }
    // Kernel FIQ/SError still draws the stop screen, but it did not enter through
    // the synchronous vector (D63).
    sync_handler(frame)
}

extern "C" fn irq_handler(frame: &mut TrapFrame) -> *mut TrapFrame {
    let _ = super::gic::handle_irq();
    let from_user = frame.spsr & 0xF == 0;
    let reason = if from_user {
        crate::weave::Switch::Preempt
    } else {
        crate::weave::Switch::None
    };
    crate::weave::maybe_switch(frame as *mut TrapFrame as *mut u8, from_user, reason)
        as *mut TrapFrame
}

const EC_SVC_A64: u64 = 0x15;

extern "C" fn sync_handler(frame: &mut TrapFrame) -> *mut TrapFrame {
    let ec = (frame.esr >> 26) & 0x3f;
    let from_user = frame.spsr & 0xF == 0;
    if ec == EC_SVC_A64 && from_user {
        return crate::weave::handle_syscall(frame as *mut TrapFrame as *mut u8) as *mut TrapFrame;
    }
    let exec = ec == EC_IABT_SAME || ec == EC_IABT_LOWER;
    let data = ec == EC_DABT_SAME || ec == EC_DABT_LOWER;
    let write = data && (frame.esr & (1 << 6)) != 0;
    if (exec || data)
        && let Some(resume) = trap::catch_memory_fault(Fault {
            vector: frame.esr,
            addr: frame.far,
            write,
            exec,
        })
    {
        frame.elr = resume;
        return frame;
    }
    if from_user && crate::weave::running() {
        let why = if exec || data {
            "page fault"
        } else if ec == 0x00 {
            "undefined instruction"
        } else {
            "exception"
        };
        let fault_addr = if exec || data { frame.far } else { 0 };
        return crate::weave::kill_current(frame as *mut TrapFrame as *mut u8, why, fault_addr)
            as *mut TrapFrame;
    }
    let kind = exception_kind(ec);
    let addr = if exec || data { frame.far } else { 0 };
    let mut regs = [Reg { name: "", value: 0 }; 36];
    const NAMES: [&str; 31] = [
        "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13",
        "x14", "x15", "x16", "x17", "x18", "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26",
        "x27", "x28", "x29", "x30",
    ];
    for i in 0..31 {
        regs[i] = Reg {
            name: NAMES[i],
            value: frame.x[i],
        };
    }
    // SP at the faulting instruction: the stub subtracted FRAME before saving.
    let sp = frame as *const TrapFrame as u64 + FRAME as u64;
    regs[31] = Reg {
        name: "sp",
        value: sp,
    };
    regs[32] = Reg {
        name: "elr",
        value: frame.elr,
    };
    regs[33] = Reg {
        name: "spsr",
        value: frame.spsr,
    };
    regs[34] = Reg {
        name: "esr",
        value: frame.esr,
    };
    regs[35] = Reg {
        name: "far",
        value: addr,
    };
    if (data || exec) && crate::paging::is_kernel_stack_guard(addr) {
        trap::kernel_stack_guard(addr);
    }
    trap::unexpected(&ExceptionInfo {
        kind,
        vector: frame.vector,
        addr,
        pc: frame.elr,
        regs: &regs,
        pc_label: zelqa_gfx::scenes::EXC_PC_A64,
        addr_label: zelqa_gfx::scenes::EXC_ADDR_A64,
        esr: Some(frame.esr),
        mask_iss: data || exec,
    });
}

fn exception_kind(ec: u64) -> &'static str {
    match ec {
        0x00 => "Udefinert instruksjon",
        0x20 | 0x21 => "Instruksjonsavbrudd",
        0x24 | 0x25 => "Dataavbrudd",
        _ => "Synkront unntak",
    }
}

/// Sets the fixture GPRs and executes `udf #0` (`test=exception-screen`).
pub fn raise_exception_screen_test() -> ! {
    // 0xA0A0_0000_0000_000N is not a single logical immediate, so movz+movk.
    // SAFETY: we never return; `udf` is the undefined instruction the test wants.
    unsafe {
        core::arch::asm!(
            "movz x0,  #0x0000",
            "movk x0,  #0xA0A0, lsl #48",
            "movz x1,  #0x0001",
            "movk x1,  #0xA0A0, lsl #48",
            "movz x2,  #0x0002",
            "movk x2,  #0xA0A0, lsl #48",
            "movz x3,  #0x0003",
            "movk x3,  #0xA0A0, lsl #48",
            "movz x4,  #0x0004",
            "movk x4,  #0xA0A0, lsl #48",
            "movz x5,  #0x0005",
            "movk x5,  #0xA0A0, lsl #48",
            "movz x6,  #0x0006",
            "movk x6,  #0xA0A0, lsl #48",
            "movz x7,  #0x0007",
            "movk x7,  #0xA0A0, lsl #48",
            "movz x8,  #0x0008",
            "movk x8,  #0xA0A0, lsl #48",
            "movz x9,  #0x0009",
            "movk x9,  #0xA0A0, lsl #48",
            "movz x10, #0x000A",
            "movk x10, #0xA0A0, lsl #48",
            "movz x11, #0x000B",
            "movk x11, #0xA0A0, lsl #48",
            "movz x12, #0x000C",
            "movk x12, #0xA0A0, lsl #48",
            "movz x13, #0x000D",
            "movk x13, #0xA0A0, lsl #48",
            "movz x14, #0x000E",
            "movk x14, #0xA0A0, lsl #48",
            "movz x15, #0x000F",
            "movk x15, #0xA0A0, lsl #48",
            "movz x16, #0x0010",
            "movk x16, #0xA0A0, lsl #48",
            "movz x17, #0x0011",
            "movk x17, #0xA0A0, lsl #48",
            "movz x18, #0x0012",
            "movk x18, #0xA0A0, lsl #48",
            "movz x19, #0x0013",
            "movk x19, #0xA0A0, lsl #48",
            "movz x20, #0x0014",
            "movk x20, #0xA0A0, lsl #48",
            "movz x21, #0x0015",
            "movk x21, #0xA0A0, lsl #48",
            "movz x22, #0x0016",
            "movk x22, #0xA0A0, lsl #48",
            "movz x23, #0x0017",
            "movk x23, #0xA0A0, lsl #48",
            "movz x24, #0x0018",
            "movk x24, #0xA0A0, lsl #48",
            "movz x25, #0x0019",
            "movk x25, #0xA0A0, lsl #48",
            "movz x26, #0x001A",
            "movk x26, #0xA0A0, lsl #48",
            "movz x27, #0x001B",
            "movk x27, #0xA0A0, lsl #48",
            "movz x28, #0x001C",
            "movk x28, #0xA0A0, lsl #48",
            "udf #0",
            options(noreturn),
        );
    }
}

/// Preloads the fixture GPRs and writes to a known unmapped address (`test=exception-fault`).
pub fn raise_exception_fault_test() -> ! {
    // 0x0000_0BAD_CAFE_0000 == EXCEPTION_FAULT_VA, split into movz/movk immediates.
    const _: () = assert!(zelqa_gfx::scenes::EXCEPTION_FAULT_VA == 0x0000_0BAD_CAFE_0000);
    // 0xA0A0_0000_0000_000N and the fault VA are not single logical immediates.
    // SAFETY: we never return; the store is the data abort the test wants.
    unsafe {
        core::arch::asm!(
            "movz x0,  #0x0000",
            "movk x0,  #0xA0A0, lsl #48",
            "movz x1,  #0x0001",
            "movk x1,  #0xA0A0, lsl #48",
            "movz x2,  #0x0002",
            "movk x2,  #0xA0A0, lsl #48",
            "movz x3,  #0x0003",
            "movk x3,  #0xA0A0, lsl #48",
            "movz x4,  #0x0004",
            "movk x4,  #0xA0A0, lsl #48",
            "movz x5,  #0x0005",
            "movk x5,  #0xA0A0, lsl #48",
            "movz x6,  #0x0006",
            "movk x6,  #0xA0A0, lsl #48",
            "movz x7,  #0x0007",
            "movk x7,  #0xA0A0, lsl #48",
            "movz x8,  #0x0008",
            "movk x8,  #0xA0A0, lsl #48",
            "movz x9,  #0x0009",
            "movk x9,  #0xA0A0, lsl #48",
            "movz x10, #0x000A",
            "movk x10, #0xA0A0, lsl #48",
            "movz x11, #0x000B",
            "movk x11, #0xA0A0, lsl #48",
            "movz x12, #0x000C",
            "movk x12, #0xA0A0, lsl #48",
            "movz x13, #0x000D",
            "movk x13, #0xA0A0, lsl #48",
            "movz x14, #0x000E",
            "movk x14, #0xA0A0, lsl #48",
            "movz x15, #0x000F",
            "movk x15, #0xA0A0, lsl #48",
            "movz x17, #0x0011",
            "movk x17, #0xA0A0, lsl #48",
            "movz x18, #0x0012",
            "movk x18, #0xA0A0, lsl #48",
            "movz x19, #0x0013",
            "movk x19, #0xA0A0, lsl #48",
            "movz x20, #0x0014",
            "movk x20, #0xA0A0, lsl #48",
            "movz x21, #0x0015",
            "movk x21, #0xA0A0, lsl #48",
            "movz x22, #0x0016",
            "movk x22, #0xA0A0, lsl #48",
            "movz x23, #0x0017",
            "movk x23, #0xA0A0, lsl #48",
            "movz x24, #0x0018",
            "movk x24, #0xA0A0, lsl #48",
            "movz x25, #0x0019",
            "movk x25, #0xA0A0, lsl #48",
            "movz x26, #0x001A",
            "movk x26, #0xA0A0, lsl #48",
            "movz x27, #0x001B",
            "movk x27, #0xA0A0, lsl #48",
            "movz x28, #0x001C",
            "movk x28, #0xA0A0, lsl #48",
            "movz x16, #0x0000",
            "movk x16, #0xCAFE, lsl #16",
            "movk x16, #0x0BAD, lsl #32",
            "strb wzr, [x16]",
            options(noreturn),
        );
    }
}

fn kva(addr: u64) -> u64 {
    // Only lift once we are already running in the higher half; the first
    // `init_exceptions` runs before the tables exist.
    let here = kva as *const () as u64;
    if here >= zelqa_paging::DIRECT_OFFSET && addr != 0 && addr < zelqa_paging::DIRECT_OFFSET {
        addr + zelqa_paging::DIRECT_OFFSET
    } else {
        addr
    }
}

/// Installs the vector table at the current exception level.
///
/// # Safety
/// Called once on the boot CPU with exceptions masked.
pub unsafe fn init_exceptions() {
    unsafe extern "C" {
        fn exception_vectors();
    }
    let vbar = kva(exception_vectors as *const () as u64);
    if vbar & 0x7ff != 0 {
        // The table must be 2 KiB-aligned; a misaligned VBAR would be ignored.
        crate::kprintln!("exception: VBAR is not aligned ({vbar:#x})");
    }
    let el = mmu::current_el();
    // SAFETY: `vbar` points at our 2 KiB-aligned vector table.
    unsafe {
        match el {
            1 => asm!("msr vbar_el1, {0}", "isb", in(reg) vbar, options(nomem, nostack)),
            2 => asm!("msr vbar_el2, {0}", "isb", in(reg) vbar, options(nomem, nostack)),
            _ => {}
        }
    }
}

/// Switches TTBR0/TTBR1 to the kernel's own tables, after dropping to EL1 if needed.
///
/// # Safety
/// `low` identity-maps the kernel, this stack, and live devices; `high` maps the
/// same ranges at [`zelqa_paging::DIRECT_OFFSET`].
pub unsafe fn activate_own_tables(low: u64, high: u64) -> Result<(), &'static str> {
    if low & 0xfff != 0 || high & 0xfff != 0 {
        return Err("page-table root is not aligned");
    }
    // SAFETY: we may still be on the firmware/D27 identity map at EL2.
    unsafe { mmu::drop_to_el1_if_needed()? };
    // SAFETY: both roots are 4 KiB-aligned and cover the kernel and this stack.
    unsafe { mmu::activate_own(low, high) }
}

core::arch::global_asm!(
    ".globl paging_probe_read",
    "paging_probe_read:",
    "stp x19, x30, [sp, #-32]!",
    "str x0, [sp, #16]",
    "mov x19, sp",
    "adr x0, paging_probe_read_resume",
    "bl {arm}",
    "ldr x0, [x19, #16]",
    "ldrb w1, [x0]",
    "mov sp, x19",
    "ldp x19, x30, [sp], #32",
    "mov w0, #0",
    "ret",
    "paging_probe_read_resume:",
    "mov sp, x19",
    "ldp x19, x30, [sp], #32",
    "mov w0, #1",
    "ret",
    arm = sym arm_hook,
);

core::arch::global_asm!(
    // Both probes keep a frame {x19, x30} for their whole body: the resume path restores
    // the stack from x19 and the return address from the frame, because `blr` overwrites
    // x30 before the target's fetch faults.
    ".globl paging_probe_write",
    "paging_probe_write:",
    "stp x19, x30, [sp, #-32]!",
    "str x0, [sp, #16]",
    "mov x19, sp",
    "adr x0, paging_probe_write_resume",
    "bl {arm}",
    "ldr x0, [x19, #16]",
    "mov w1, #1",
    "strb w1, [x0]",
    "mov sp, x19",
    "ldp x19, x30, [sp], #32",
    "mov w0, #0",
    "ret",
    "paging_probe_write_resume:",
    "mov sp, x19",
    "ldp x19, x30, [sp], #32",
    "mov w0, #1",
    "ret",
    ".globl paging_probe_exec",
    "paging_probe_exec:",
    "stp x19, x30, [sp, #-32]!",
    "str x0, [sp, #16]",
    "mov x19, sp",
    "adr x0, paging_probe_exec_resume",
    "bl {arm}",
    "ldr x0, [x19, #16]",
    "blr x0",
    "mov sp, x19",
    "ldp x19, x30, [sp], #32",
    "mov w0, #0",
    "ret",
    "paging_probe_exec_resume:",
    "mov sp, x19",
    "ldp x19, x30, [sp], #32",
    "mov w0, #1",
    "ret",
    arm = sym arm_hook,
);

core::arch::global_asm!(
    ".globl user_memcpy",
    "user_memcpy:",
    "stp x19, x30, [sp, #-48]!",
    "stp x0, x1, [sp, #16]",
    "str x2, [sp, #32]",
    "mov x19, sp",
    "adr x0, user_memcpy_fault",
    "bl {arm}",
    "ldp x0, x1, [x19, #16]",
    "ldr x2, [x19, #32]",
    "cbz x2, 2f",
    "1:",
    "ldrb w3, [x1], #1",
    "strb w3, [x0], #1",
    "subs x2, x2, #1",
    "b.ne 1b",
    "2:",
    "mov sp, x19",
    "ldp x19, x30, [sp], #48",
    "mov w0, #0",
    "ret",
    "user_memcpy_fault:",
    "mov sp, x19",
    "ldp x19, x30, [sp], #48",
    "mov w0, #1",
    "ret",
    arm = sym arm_hook,
);

extern "C" fn arm_hook(resume: u64) {
    trap::arm(resume);
}

unsafe extern "C" {
    fn paging_probe_read(addr: *const u8) -> u32;
    fn paging_probe_write(addr: *mut u8) -> u32;
    fn paging_probe_exec(addr: *const u8) -> u32;
    fn user_memcpy(dst: *mut u8, src: *const u8, len: usize) -> u32;
}

/// True when ID_AA64MMFR1_EL1.PAN is non-zero (FEAT_PAN or FEAT_PAN+UAO).
fn pan_supported() -> bool {
    let mmfr1: u64;
    // SAFETY: reading an ID register has no side effects.
    unsafe {
        asm!(
            "mrs {}, id_aa64mmfr1_el1",
            out(reg) mmfr1,
            options(nomem, nostack, preserves_flags),
        );
    }
    (mmfr1 >> 20) & 0xf != 0
}

/// Raw PSTATE.PAN read via `mrs x0, pan` (encoding 0xd5384260).
fn pstate_pan_raw() -> u64 {
    let v: u64;
    // SAFETY: reading PSTATE.PAN has no side effects; only called when FEAT_PAN exists.
    unsafe {
        asm!(
            ".inst 0xd5384260",
            out("x0") v,
            options(nomem, nostack, preserves_flags)
        )
    };
    v
}

/// True when PSTATE.PAN is set (`mrs x0, pan` returns it in bit 22).
fn pstate_pan() -> bool {
    pstate_pan_raw() & (1 << 22) != 0
}

/// True when SCTLR_EL1.SPAN is set (bit 23), so EL1 entries from EL0 set PAN.
fn pan_span_set() -> bool {
    let sctlr: u64;
    // SAFETY: reading SCTLR_EL1 has no side effects.
    unsafe {
        asm!(
            "mrs {}, sctlr_el1",
            out(reg) sctlr,
            options(nomem, nostack, preserves_flags),
        );
    }
    sctlr & (1 << 23) != 0
}

/// Clears PSTATE.PAN for a bounded user copy (`msr pan, #0`, encoding 0xd500409f).
fn pan_clear() {
    // SAFETY: only called when FEAT_PAN exists; PAN is restored by `pan_set`.
    unsafe { asm!(".inst 0xd500409f", options(nomem, nostack, preserves_flags)) };
}

/// Sets PSTATE.PAN after a user copy (`msr pan, #1`, encoding 0xd500419f).
fn pan_set() {
    // SAFETY: only called when FEAT_PAN exists; sets the privileged-access-never bit.
    unsafe { asm!(".inst 0xd500419f", options(nomem, nostack, preserves_flags)) };
}

/// Enables PAN on this CPU when supported: SCTLR_EL1.SPAN makes EL1 entries from
/// EL0 set PSTATE.PAN, and PSTATE.PAN starts set while in kernel mode.
pub(super) fn enable_pan() -> bool {
    if !pan_supported() {
        return false;
    }
    // SAFETY: SCTLR_EL1.SPAN is enabled only when FEAT_PAN exists.
    unsafe {
        let mut sctlr: u64;
        asm!(
            "mrs {}, sctlr_el1",
            out(reg) sctlr,
            options(nomem, nostack, preserves_flags),
        );
        sctlr |= 1 << 23;
        asm!(
            "msr sctlr_el1, {}",
            "isb",
            in(reg) sctlr,
            options(nomem, nostack),
        );
    }
    pan_set();
    true
}

/// `(supported, active)`: user pages are executable only at EL0 (PXN is always set).
pub fn user_exec_protection() -> (bool, bool) {
    (true, true)
}

/// `(supported, active)`: PAN blocks kernel data access to user pages unless cleared.
pub fn user_data_protection() -> (bool, bool) {
    let supported = pan_supported();
    (supported, supported && pan_span_set() && pstate_pan())
}

/// Copies `len` bytes. A fault resumes and returns false; the kernel does not stop.
/// Interrupts are masked while PAN is cleared so no other context runs without it.
pub fn user_copy(dst: *mut u8, src: *const u8, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    let protect = pan_supported() && pan_span_set();
    let irq = super::irq_save();
    if protect {
        pan_clear();
    }
    // SAFETY: a fault in the copy is caught by the data-abort hook and resumed.
    let faulted = unsafe { user_memcpy(dst, src, len) } != 0;
    if protect {
        pan_set();
    }
    let _ = trap::take();
    super::irq_restore(irq);
    !faulted
}

/// Attempts a read at `addr`. Returns the fault if it was caught.
pub fn probe_read(addr: *const u8) -> Option<Fault> {
    // SAFETY: a fault here is caught and resumed by the synchronous handler.
    let faulted = unsafe { paging_probe_read(addr) } != 0;
    let f = trap::take();
    if faulted { f } else { None }
}

/// Attempts a write at `addr`. Returns the fault if it was caught.
pub fn probe_write(addr: *mut u8) -> Option<Fault> {
    // SAFETY: a fault here is caught and resumed by the synchronous handler.
    let faulted = unsafe { paging_probe_write(addr) } != 0;
    let f = trap::take();
    if faulted { f } else { None }
}

/// Attempts to execute at `addr`. Returns the fault if it was caught.
pub fn probe_exec(addr: *const u8) -> Option<Fault> {
    // SAFETY: a fault here is caught and resumed by the synchronous handler.
    let faulted = unsafe { paging_probe_exec(addr) } != 0;
    let f = trap::take();
    if faulted { f } else { None }
}

/// Saved callee-saved registers of the kernel test thread, used to leave user mode.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct BootCtx {
    pub ip: u64,
    pub sp: u64,
    pub x19: u64,
    pub x20: u64,
    pub x21: u64,
    pub x22: u64,
    pub x23: u64,
    pub x24: u64,
    pub x25: u64,
    pub x26: u64,
    pub x27: u64,
    pub x28: u64,
    pub x29: u64,
    pub x30: u64,
}

impl BootCtx {
    pub const fn empty() -> Self {
        BootCtx {
            ip: 0,
            sp: 0,
            x19: 0,
            x20: 0,
            x21: 0,
            x22: 0,
            x23: 0,
            x24: 0,
            x25: 0,
            x26: 0,
            x27: 0,
            x28: 0,
            x29: 0,
            x30: 0,
        }
    }
}

unsafe extern "C" {
    fn exception_return();
}

/// The vector table already has a lower-EL path; enable PAN when the CPU has it.
pub fn init_user_mode() -> Result<(), &'static str> {
    super::fp_enable();
    let _ = enable_pan();
    Ok(())
}

pub fn set_kernel_stack(_top: u64) {}

pub fn set_user_sp(sp: u64) {
    // SAFETY: SP_EL0 is the user stack; we are at EL1.
    unsafe { asm!("msr sp_el0, {0}", in(reg) sp, options(nomem, nostack, preserves_flags)) };
}

/// AArch64 has no direction flag; see the x86-64 function of the same name.
pub fn kernel_df_clear() -> bool {
    true
}

/// AArch64 has no direction flag; see the x86-64 function of the same name.
pub fn frame_user_df(_frame: *mut u8) -> bool {
    false
}

/// The user stack pointer of the Weave that trapped (SP_EL0; not part of the frame).
pub fn read_user_sp(_frame: *mut u8) -> u64 {
    let sp: u64;
    // SAFETY: reading SP_EL0 at EL1 has no side effects.
    unsafe { asm!("mrs {0}, sp_el0", out(reg) sp, options(nomem, nostack, preserves_flags)) };
    sp
}

pub fn build_user_frame(
    kstack_top: u64,
    entry: u64,
    user_sp: u64,
    arg0: u64,
    arg1: u64,
    arg2: u64,
) -> *mut u8 {
    let size = FRAME as u64;
    let ptr = (kstack_top - size) as *mut TrapFrame;
    let mut x = [0u64; 31];
    x[19] = arg0;
    x[20] = arg1;
    x[21] = arg2;
    // SAFETY: the kernel stack is exclusive to this Weave and has room for the frame.
    unsafe {
        ptr.write(TrapFrame {
            x,
            elr: entry,
            spsr: 0, // EL0t, DAIF unmasked
            esr: 0,
            far: 0,
            vector: 0,
        });
    }
    let _ = user_sp; // loaded into SP_EL0 by `set_user_sp` before the first ERET
    ptr as *mut u8
}

/// Program counter in a user TrapFrame, for crash reports (M6).
pub fn frame_pc(frame: *mut u8) -> u64 {
    // SAFETY: `frame` points at the TrapFrame built by the AArch64 exception entry.
    unsafe { (*(frame as *const TrapFrame)).elr }
}

pub fn syscall_args(frame: *mut u8) -> (u64, u64, u64, u64) {
    // SAFETY: `frame` is a TrapFrame on a kernel stack.
    let f = unsafe { &*(frame as *mut TrapFrame) };
    (f.x[8], f.x[0], f.x[1], f.x[2])
}

/// Fourth syscall argument (x3).
pub fn syscall_arg3(frame: *mut u8) -> u64 {
    // SAFETY: `frame` is a TrapFrame on a kernel stack.
    unsafe { (*(frame as *mut TrapFrame)).x[3] }
}

/// A kernel-mode frame for the idle Weave. `eret` returns to `entry` at EL1h with IRQs unmasked.
pub fn build_kernel_frame(kstack_top: u64, entry: u64, _stack: u64) -> *mut u8 {
    let size = FRAME as u64;
    let ptr = (kstack_top - size) as *mut TrapFrame;
    // SAFETY: the kernel stack is exclusive and has room for the frame.
    unsafe {
        ptr.write(TrapFrame {
            x: [0; 31],
            elr: entry,
            spsr: 0x5, // EL1h, DAIF clear so the timer IRQ is taken
            esr: 0,
            far: 0,
            vector: 0,
        });
    }
    ptr as *mut u8
}

/// The lower-EL synchronous, IRQ, FIQ and SError slots branch to different code (D63).
pub fn vectors_are_distinct() -> Result<(), &'static str> {
    unsafe extern "C" {
        fn exception_vectors();
    }
    let base = exception_vectors as *const u8 as u64;
    let target = |off: u64| -> u64 {
        let at = base + off + 12;
        // SAFETY: `at` is inside the vector table, which is mapped executable and readable.
        let ins = unsafe { (at as *const u32).read_volatile() };
        let imm = (ins & 0x03ff_ffff) as i32;
        let simm = (imm << 6) >> 6;
        at.wrapping_add((simm as i64).wrapping_mul(4) as u64)
    };
    let sync = target(0x400);
    let irq = target(0x480);
    let fiq = target(0x500);
    let serr = target(0x580);
    if sync == fiq || sync == serr || fiq == serr || irq == fiq || irq == serr || sync == irq {
        Err("SError or FIQ shares a vector entry with another class")
    } else {
        Ok(())
    }
}

pub fn set_syscall_result(frame: *mut u8, value: u64) {
    // SAFETY: same as `syscall_args`.
    unsafe { (*(frame as *mut TrapFrame)).x[0] = value };
}

/// Saves the boot context and jumps into a user trap frame (`exception_return`). Returns
/// whether the callee-saved registers came back intact when `resume_boot` returned here.
///
/// # Safety
/// `frame` is a valid TrapFrame on a kernel stack; `boot` is exclusively owned.
pub unsafe fn capture_boot_and_enter(frame: *mut u8, boot: *mut BootCtx) -> bool {
    let restored: u64;
    // SAFETY: per the function contract; `exception_return` expects the frame at SP.
    unsafe {
        asm!(
            // Park the caller's callee-saved registers on the stack and put known
            // values in their place, so that the return through `resume_boot` can be
            // checked: every one of them must come back holding its canary.
            "sub sp, sp, #80",
            "stp x19, x20, [sp, #0]",
            "stp x21, x22, [sp, #16]",
            "stp x23, x24, [sp, #32]",
            "stp x25, x26, [sp, #48]",
            "stp x27, x28, [sp, #64]",
            "mov x19, #1299",
            "mov x20, #1300",
            "mov x21, #1301",
            "mov x22, #1302",
            "mov x23, #1303",
            "mov x24, #1304",
            "mov x25, #1305",
            "mov x26, #1306",
            "mov x27, #1307",
            "mov x28, #1308",
            "adr x9, 2f",
            "str x9, [x0]",
            "mov x9, sp",
            "str x9, [x0, #8]",
            "stp x19, x20, [x0, #16]",
            "stp x21, x22, [x0, #32]",
            "stp x23, x24, [x0, #48]",
            "stp x25, x26, [x0, #64]",
            "stp x27, x28, [x0, #80]",
            "stp x29, x30, [x0, #96]",
            "mov sp, x1",
            "br x2",
            "2:",
            "mov x0, #0",
            "cmp x19, #1299",
            "b.ne 3f",
            "cmp x20, #1300",
            "b.ne 3f",
            "cmp x21, #1301",
            "b.ne 3f",
            "cmp x22, #1302",
            "b.ne 3f",
            "cmp x23, #1303",
            "b.ne 3f",
            "cmp x24, #1304",
            "b.ne 3f",
            "cmp x25, #1305",
            "b.ne 3f",
            "cmp x26, #1306",
            "b.ne 3f",
            "cmp x27, #1307",
            "b.ne 3f",
            "cmp x28, #1308",
            "b.ne 3f",
            "mov x0, #1",
            "3:",
            "ldp x19, x20, [sp, #0]",
            "ldp x21, x22, [sp, #16]",
            "ldp x23, x24, [sp, #32]",
            "ldp x25, x26, [sp, #48]",
            "ldp x27, x28, [sp, #64]",
            "add sp, sp, #80",
            inout("x0") boot => restored,
            in("x1") frame,
            in("x2") exception_return,
            // Control comes back at `2:` from `resume_boot`, out of a trap handler:
            // only SP and the callee-saved registers are as we left them, so every
            // caller-saved register is clobbered.
            clobber_abi("C"),
        );
    }
    restored == 1
}

/// Restores the boot context saved by [`capture_boot_and_enter`].
///
/// # Safety
/// `boot` was written by a matching `capture_boot_and_enter` on this CPU.
pub unsafe fn resume_boot(boot: *mut BootCtx) -> ! {
    // SAFETY: per the function contract.
    unsafe {
        asm!(
            // Fixed scratch registers: the block overwrites every callee-saved
            // register, so no operand may be allocated to one.
            "ldp x19, x20, [x0, #16]",
            "ldp x21, x22, [x0, #32]",
            "ldp x23, x24, [x0, #48]",
            "ldp x25, x26, [x0, #64]",
            "ldp x27, x28, [x0, #80]",
            "ldp x29, x30, [x0, #96]",
            "ldr x9, [x0, #8]",
            "mov sp, x9",
            "ldr x9, [x0]",
            "br x9",
            in("x0") boot,
            options(noreturn),
        );
    }
}
