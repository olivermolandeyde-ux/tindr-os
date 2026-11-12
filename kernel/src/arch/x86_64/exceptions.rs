// SPDX-License-Identifier: Apache-2.0
//! x86-64 GDT, TSS (IST for double fault), IDT, and the memory-fault probes (D30).

use crate::trap::{self, Fault};
use core::arch::asm;
use core::mem::offset_of;
use tindr_gfx::scenes::{ExceptionInfo, Reg};

const GDT_NULL: u16 = 0;
const GDT_CODE: u16 = 0x08;
const GDT_DATA: u16 = 0x10;
const GDT_TSS: u16 = 0x18;

const VEC_PAGE_FAULT: u64 = 14;
const VEC_DOUBLE_FAULT: u64 = 8;

#[repr(C, packed)]
struct Tss {
    reserved0: u32,
    rsp: [u64; 3],
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}

#[repr(C, align(16))]
struct Ist([u8; 16 * 1024]);

static mut TSS: Tss = Tss {
    reserved0: 0,
    rsp: [0; 3],
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    reserved3: 0,
    iomap_base: 104,
};

static mut IST_STACK: Ist = Ist([0; 16 * 1024]);

/// 5 entries: null, code, data, TSS (16 bytes = two slots).
#[repr(C, align(8))]
struct Gdt([u64; 5]);

static mut GDT: Gdt = Gdt([0; 5]);

#[repr(C, packed)]
struct Gdtr {
    limit: u16,
    base: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct IdtEntry {
    lo: u16,
    selector: u16,
    ist: u8,
    flags: u8,
    mid: u16,
    hi: u32,
    reserved: u32,
}

#[repr(C, align(16))]
struct Idt([IdtEntry; 32]);

static mut IDT: Idt = Idt([IdtEntry {
    lo: 0,
    selector: 0,
    ist: 0,
    flags: 0,
    mid: 0,
    hi: 0,
    reserved: 0,
}; 32]);

#[repr(C, packed)]
struct Idtr {
    limit: u16,
    base: u64,
}

#[repr(C)]
pub struct TrapFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

core::arch::global_asm!(
    ".macro ISR n",
    ".globl isr_\\n",
    "isr_\\n:",
    "push 0",
    "push \\n",
    "jmp isr_common",
    ".endm",
    ".macro ISR_ERR n",
    ".globl isr_\\n",
    "isr_\\n:",
    "push \\n",
    "jmp isr_common",
    ".endm",
    "ISR 0",
    "ISR 1",
    "ISR 2",
    "ISR 3",
    "ISR 4",
    "ISR 5",
    "ISR 6",
    "ISR 7",
    "ISR_ERR 8",
    "ISR 9",
    "ISR_ERR 10",
    "ISR_ERR 11",
    "ISR_ERR 12",
    "ISR_ERR 13",
    "ISR_ERR 14",
    "ISR 15",
    "ISR 16",
    "ISR_ERR 17",
    "ISR 18",
    "ISR 19",
    "ISR 20",
    "ISR_ERR 21",
    "ISR 22",
    "ISR 23",
    "ISR 24",
    "ISR 25",
    "ISR 26",
    "ISR 27",
    "ISR 28",
    "ISR 29",
    "ISR 30",
    "ISR 31",
    "isr_common:",
    "push rax",
    "push rcx",
    "push rdx",
    "push rbx",
    "push rbp",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "mov rdi, rsp",
    "call {handler}",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rbp",
    "pop rbx",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "add rsp, 16",
    "iretq",
    handler = sym isr_handler,
);

unsafe extern "C" {
    fn isr_0();
    fn isr_1();
    fn isr_2();
    fn isr_3();
    fn isr_4();
    fn isr_5();
    fn isr_6();
    fn isr_7();
    fn isr_8();
    fn isr_9();
    fn isr_10();
    fn isr_11();
    fn isr_12();
    fn isr_13();
    fn isr_14();
    fn isr_15();
    fn isr_16();
    fn isr_17();
    fn isr_18();
    fn isr_19();
    fn isr_20();
    fn isr_21();
    fn isr_22();
    fn isr_23();
    fn isr_24();
    fn isr_25();
    fn isr_26();
    fn isr_27();
    fn isr_28();
    fn isr_29();
    fn isr_30();
    fn isr_31();
}

fn handlers() -> [unsafe extern "C" fn(); 32] {
    [
        isr_0, isr_1, isr_2, isr_3, isr_4, isr_5, isr_6, isr_7, isr_8, isr_9, isr_10, isr_11,
        isr_12, isr_13, isr_14, isr_15, isr_16, isr_17, isr_18, isr_19, isr_20, isr_21, isr_22,
        isr_23, isr_24, isr_25, isr_26, isr_27, isr_28, isr_29, isr_30, isr_31,
    ]
}

/// Installs our GDT, TSS and IDT. Interrupts stay masked.
///
/// # Safety
/// Called once on the boot CPU, before any intentional fault and before we leave the
/// firmware's page tables.
pub unsafe fn init_exceptions() {
    // SAFETY: exclusive access on the boot CPU before interrupts are enabled.
    let tss = unsafe { &mut *core::ptr::addr_of_mut!(TSS) };
    // SAFETY: exclusive access on the boot CPU before interrupts are enabled.
    let ist = unsafe { &*core::ptr::addr_of!(IST_STACK) };
    tss.ist[0] = ist.0.as_ptr() as u64 + ist.0.len() as u64;
    tss.iomap_base = core::mem::size_of::<Tss>() as u16;

    let tss_addr = tss as *mut Tss as u64;
    let tss_limit = (core::mem::size_of::<Tss>() - 1) as u64;
    let tss_lo = (tss_limit & 0xffff)
        | ((tss_addr & 0xffff) << 16)
        | (((tss_addr >> 16) & 0xff) << 32)
        | (0x89u64 << 40) // present, type = 64-bit TSS available
        | (((tss_addr >> 24) & 0xff) << 56);
    let tss_hi = tss_addr >> 32;

    // 64-bit kernel code: P, S, L, type=XA (0xA). Data: P, S, type=WA (0x2).
    let code = 0x00AF_9A00_0000_FFFF;
    let data = 0x00AF_9200_0000_FFFF;
    // SAFETY: exclusive write of the GDT before `lgdt`.
    let gdt = unsafe { &mut *core::ptr::addr_of_mut!(GDT) };
    gdt.0 = [0, code, data, tss_lo, tss_hi];

    let gdtr = Gdtr {
        limit: (core::mem::size_of::<Gdt>() - 1) as u16,
        base: gdt as *mut Gdt as u64,
    };
    // SAFETY: `gdt` is a valid table; we reload every segment selector to match.
    unsafe {
        asm!(
            "lgdt [{gdtr}]",
            "push {code}",
            "lea {tmp}, [rip + 2f]",
            "push {tmp}",
            "retfq",
            "2:",
            "mov {tmp:x}, {data}",
            "mov ds, {tmp:x}",
            "mov es, {tmp:x}",
            "mov ss, {tmp:x}",
            "mov {tmp:x}, {tss}",
            "ltr {tmp:x}",
            gdtr = in(reg) &gdtr,
            code = const GDT_CODE as u64,
            data = const GDT_DATA,
            tss = const GDT_TSS,
            tmp = out(reg) _,
        );
    }

    // SAFETY: exclusive write of the IDT before `lidt`.
    let idt = unsafe { &mut *core::ptr::addr_of_mut!(IDT) };
    for (i, h) in handlers().into_iter().enumerate() {
        let addr = h as *const () as u64;
        let ist = if i as u64 == VEC_DOUBLE_FAULT { 1 } else { 0 };
        idt.0[i] = IdtEntry {
            lo: addr as u16,
            selector: GDT_CODE,
            ist,
            flags: 0x8E, // present, interrupt gate, DPL 0
            mid: (addr >> 16) as u16,
            hi: (addr >> 32) as u32,
            reserved: 0,
        };
    }
    let idtr = Idtr {
        limit: (core::mem::size_of::<Idt>() - 1) as u16,
        base: idt as *mut Idt as u64,
    };
    // SAFETY: `idt` is filled for vectors 0..31; IRQs stay masked so unused vectors are not
    // needed yet.
    unsafe { asm!("lidt [{0}]", in(reg) &idtr, options(nostack)) };
}

/// Switches to our page tables, with NXE and write-protect on.
///
/// # Safety
/// `root` is a PML4 that identity-maps the kernel, this stack, and every live device.
pub unsafe fn activate_own_tables(root: u64) -> Result<(), &'static str> {
    if root & 0xfff != 0 {
        return Err("page-table root is not aligned");
    }
    // SAFETY: we enable NXE (so the NX bit is not reserved), set CR0.WP so kernel writes
    // to read-only pages fault, then load CR3.
    unsafe {
        let mut efer_lo: u32;
        let mut efer_hi: u32;
        asm!(
            "rdmsr",
            in("ecx") 0xC000_0080u32,
            out("eax") efer_lo,
            out("edx") efer_hi,
            options(nomem, nostack, preserves_flags),
        );
        efer_lo |= 1 << 11; // NXE
        asm!(
            "wrmsr",
            in("ecx") 0xC000_0080u32,
            in("eax") efer_lo,
            in("edx") efer_hi,
            options(nomem, nostack, preserves_flags),
        );
        // CR4.PGE is toggled off around the CR3 load so global firmware translations
        // (G=1) cannot outlive the switch and hide our NX / read-only bits.
        asm!(
            "mov {cr0}, cr0",
            "or {cr0}, {wp}",
            "mov cr0, {cr0}",
            "mov {cr4}, cr4",
            "and {cr4}, {pge_off}",
            "mov cr4, {cr4}",
            "mov cr3, {root}",
            "or {cr4}, {pge}",
            "mov cr4, {cr4}",
            cr0 = out(reg) _,
            cr4 = out(reg) _,
            wp = const 1u64 << 16,
            pge = const 1u64 << 7,
            pge_off = const !(1u64 << 7),
            root = in(reg) root,
            options(nostack),
        );
    }
    Ok(())
}

extern "C" fn isr_handler(frame: &mut TrapFrame) {
    let mut addr = 0u64;
    let mut write = false;
    let mut exec = false;
    if frame.vector == VEC_PAGE_FAULT {
        // SAFETY: reading CR2 after a page fault is the documented way to get the address.
        unsafe { asm!("mov {}, cr2", out(reg) addr, options(nomem, nostack, preserves_flags)) };
        write = frame.error & (1 << 1) != 0;
        exec = frame.error & (1 << 4) != 0;
    }
    if frame.vector == VEC_PAGE_FAULT
        && let Some(resume) = trap::catch_memory_fault(Fault {
            vector: frame.vector,
            addr,
            write,
            exec,
        })
    {
        frame.rip = resume;
        return;
    }
    let kind = exception_kind(frame.vector);
    let regs = [
        Reg {
            name: "rax",
            value: frame.rax,
        },
        Reg {
            name: "rbx",
            value: frame.rbx,
        },
        Reg {
            name: "rcx",
            value: frame.rcx,
        },
        Reg {
            name: "rdx",
            value: frame.rdx,
        },
        Reg {
            name: "rsi",
            value: frame.rsi,
        },
        Reg {
            name: "rdi",
            value: frame.rdi,
        },
        Reg {
            name: "rbp",
            value: frame.rbp,
        },
        Reg {
            name: "rsp",
            value: frame.rsp,
        },
        Reg {
            name: "r8",
            value: frame.r8,
        },
        Reg {
            name: "r9",
            value: frame.r9,
        },
        Reg {
            name: "r10",
            value: frame.r10,
        },
        Reg {
            name: "r11",
            value: frame.r11,
        },
        Reg {
            name: "r12",
            value: frame.r12,
        },
        Reg {
            name: "r13",
            value: frame.r13,
        },
        Reg {
            name: "r14",
            value: frame.r14,
        },
        Reg {
            name: "r15",
            value: frame.r15,
        },
        Reg {
            name: "rip",
            value: frame.rip,
        },
        Reg {
            name: "rflags",
            value: frame.rflags,
        },
    ];
    trap::unexpected(&ExceptionInfo {
        kind,
        vector: frame.vector,
        addr,
        pc: frame.rip,
        regs: &regs,
    });
}

fn exception_kind(vector: u64) -> &'static str {
    match vector {
        0 => "Deling på null",
        6 => "Ugyldig instruksjon",
        8 => "Dobbeltfeil",
        13 => "Generell beskyttelse",
        14 => "Sidefeil",
        _ => "Unntak",
    }
}

/// Sets the fixture GPRs and executes `ud2` (`test=exception-screen`).
pub fn raise_exception_screen_test() -> ! {
    // SAFETY: we never return; `ud2` is the undefined-opcode exception the test wants.
    unsafe {
        core::arch::asm!(
            "mov rax, {rax}",
            "mov rbx, {rbx}",
            "mov rcx, {rcx}",
            "mov rdx, {rdx}",
            "mov rsi, {rsi}",
            "mov rdi, {rdi}",
            "mov r8, {r8}",
            "mov r9, {r9}",
            "mov r10, {r10}",
            "mov r11, {r11}",
            "mov r12, {r12}",
            "mov r13, {r13}",
            "mov r14, {r14}",
            "mov r15, {r15}",
            "ud2",
            rax = const 0xA0A0_0000_0000_0001u64,
            rbx = const 0xA0A0_0000_0000_0002u64,
            rcx = const 0xA0A0_0000_0000_0003u64,
            rdx = const 0xA0A0_0000_0000_0004u64,
            rsi = const 0xA0A0_0000_0000_0005u64,
            rdi = const 0xA0A0_0000_0000_0006u64,
            r8 = const 0xA0A0_0000_0000_0008u64,
            r9 = const 0xA0A0_0000_0000_0009u64,
            r10 = const 0xA0A0_0000_0000_000Au64,
            r11 = const 0xA0A0_0000_0000_000Bu64,
            r12 = const 0xA0A0_0000_0000_000Cu64,
            r13 = const 0xA0A0_0000_0000_000Du64,
            r14 = const 0xA0A0_0000_0000_000Eu64,
            r15 = const 0xA0A0_0000_0000_000Fu64,
            options(noreturn),
        );
    }
}

core::arch::global_asm!(
    ".globl paging_probe_write",
    "paging_probe_write:",
    // rdi = address. Save it, arm the hook, restore, try a write.
    "push rdi",
    "lea rdi, [rip + paging_probe_write_resume]",
    "call {arm}",
    "pop rdi",
    "mov byte ptr [rdi], 1",
    "xor eax, eax",
    "ret",
    "paging_probe_write_resume:",
    "mov eax, 1",
    "ret",
    ".globl paging_probe_exec",
    "paging_probe_exec:",
    // `call` pushes a return address before the target's fetch faults, so the resume
    // path must restore rsp from a callee-saved register instead of trusting the stack.
    "push rbx",
    "mov rbx, rsp",
    "push rdi",
    "lea rdi, [rip + paging_probe_exec_resume]",
    "call {arm}",
    "pop rdi",
    "call rdi",
    "mov rsp, rbx",
    "pop rbx",
    "xor eax, eax",
    "ret",
    "paging_probe_exec_resume:",
    "mov rsp, rbx",
    "pop rbx",
    "mov eax, 1",
    "ret",
    arm = sym arm_hook,
);

extern "C" fn arm_hook(resume: u64) {
    trap::arm(resume);
}

unsafe extern "C" {
    fn paging_probe_write(addr: *mut u8) -> u32;
    fn paging_probe_exec(addr: *const u8) -> u32;
}

/// Attempts a write at `addr`. Returns the fault if it was caught.
pub fn probe_write(addr: *mut u8) -> Option<Fault> {
    // SAFETY: a fault here is caught and resumed by the page-fault handler.
    let faulted = unsafe { paging_probe_write(addr) } != 0;
    let f = trap::take();
    if faulted { f } else { None }
}

/// Attempts to execute at `addr`. Returns the fault if it was caught.
pub fn probe_exec(addr: *const u8) -> Option<Fault> {
    // SAFETY: a fault here is caught and resumed by the page-fault handler.
    let faulted = unsafe { paging_probe_exec(addr) } != 0;
    let f = trap::take();
    if faulted { f } else { None }
}

// Silence unused import if offset_of is not needed; keep GDT_NULL for documentation.
const _: u16 = GDT_NULL;
const _: usize = offset_of!(TrapFrame, rip);
