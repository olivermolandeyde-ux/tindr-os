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
/// User data (STAR.SYSRET_CS + 8). RPL 3 selector is 0x2B.
pub const GDT_USER_DATA: u16 = 0x28;
/// User code (STAR.SYSRET_CS + 16). RPL 3 selector is 0x33.
pub const GDT_USER_CODE: u16 = 0x30;
const USER_CS: u64 = (GDT_USER_CODE as u64) | 3;
const USER_SS: u64 = (GDT_USER_DATA as u64) | 3;

const VEC_PAGE_FAULT: u64 = 14;
const VEC_DOUBLE_FAULT: u64 = 8;

#[repr(C, packed)]
#[derive(Clone, Copy)]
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
/// Separate stack for NMI, so a non-maskable interrupt during `syscall` entry
/// (while RSP is still the user stack) cannot run on that stack (D63).
static mut NMI_STACK: Ist = Ist([0; 16 * 1024]);
static NMI_HITS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NMI_SP: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// 7 slots: null, kernel code, kernel data, TSS (two slots), user data, user code.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Gdt([u64; 7]);

static mut GDT: Gdt = Gdt([0; 7]);
static mut AP_GDT: [Gdt; 3] = [Gdt([0; 7]); 3];
const ZERO_TSS: Tss = Tss {
    reserved0: 0,
    rsp: [0; 3],
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    reserved3: 0,
    iomap_base: 104,
};
static mut AP_TSS: [Tss; 3] = [ZERO_TSS; 3];

#[derive(Clone, Copy)]
#[repr(C)]
struct Gs {
    kernel_rsp: u64,
    user_rsp: u64,
}
static mut CPU_GS: [Gs; 4] = [Gs {
    kernel_rsp: 0,
    user_rsp: 0,
}; 4];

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
struct Idt([IdtEntry; 256]);

static mut IDT: Idt = Idt([IdtEntry {
    lo: 0,
    selector: 0,
    ist: 0,
    flags: 0,
    mid: 0,
    hi: 0,
    reserved: 0,
}; 256]);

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
    ".globl irq_stubs",
    "irq_stubs:",
    ".macro IRQ n",
    ".byte 0x68",
    ".long 0",
    ".byte 0x68",
    ".long \\n",
    ".byte 0xe9",
    ".long isr_common - (. + 4)",
    ".endm",
    "IRQ 32",
    "IRQ 33",
    "IRQ 34",
    "IRQ 35",
    "IRQ 36",
    "IRQ 37",
    "IRQ 38",
    "IRQ 39",
    "IRQ 40",
    "IRQ 41",
    "IRQ 42",
    "IRQ 43",
    "IRQ 44",
    "IRQ 45",
    "IRQ 46",
    "IRQ 47",
    "IRQ 48",
    "IRQ 49",
    "IRQ 50",
    "IRQ 51",
    "IRQ 52",
    "IRQ 53",
    "IRQ 54",
    "IRQ 55",
    "IRQ 56",
    "IRQ 57",
    "IRQ 58",
    "IRQ 59",
    "IRQ 60",
    "IRQ 61",
    "IRQ 62",
    "IRQ 63",
    "IRQ 64",
    "IRQ 65",
    "IRQ 66",
    "IRQ 67",
    "IRQ 68",
    "IRQ 69",
    "IRQ 70",
    "IRQ 71",
    "IRQ 72",
    "IRQ 73",
    "IRQ 74",
    "IRQ 75",
    "IRQ 76",
    "IRQ 77",
    "IRQ 78",
    "IRQ 79",
    "IRQ 80",
    "IRQ 81",
    "IRQ 82",
    "IRQ 83",
    "IRQ 84",
    "IRQ 85",
    "IRQ 86",
    "IRQ 87",
    "IRQ 88",
    "IRQ 89",
    "IRQ 90",
    "IRQ 91",
    "IRQ 92",
    "IRQ 93",
    "IRQ 94",
    "IRQ 95",
    "IRQ 96",
    "IRQ 97",
    "IRQ 98",
    "IRQ 99",
    "IRQ 100",
    "IRQ 101",
    "IRQ 102",
    "IRQ 103",
    "IRQ 104",
    "IRQ 105",
    "IRQ 106",
    "IRQ 107",
    "IRQ 108",
    "IRQ 109",
    "IRQ 110",
    "IRQ 111",
    "IRQ 112",
    "IRQ 113",
    "IRQ 114",
    "IRQ 115",
    "IRQ 116",
    "IRQ 117",
    "IRQ 118",
    "IRQ 119",
    "IRQ 120",
    "IRQ 121",
    "IRQ 122",
    "IRQ 123",
    "IRQ 124",
    "IRQ 125",
    "IRQ 126",
    "IRQ 127",
    "IRQ 128",
    "IRQ 129",
    "IRQ 130",
    "IRQ 131",
    "IRQ 132",
    "IRQ 133",
    "IRQ 134",
    "IRQ 135",
    "IRQ 136",
    "IRQ 137",
    "IRQ 138",
    "IRQ 139",
    "IRQ 140",
    "IRQ 141",
    "IRQ 142",
    "IRQ 143",
    "IRQ 144",
    "IRQ 145",
    "IRQ 146",
    "IRQ 147",
    "IRQ 148",
    "IRQ 149",
    "IRQ 150",
    "IRQ 151",
    "IRQ 152",
    "IRQ 153",
    "IRQ 154",
    "IRQ 155",
    "IRQ 156",
    "IRQ 157",
    "IRQ 158",
    "IRQ 159",
    "IRQ 160",
    "IRQ 161",
    "IRQ 162",
    "IRQ 163",
    "IRQ 164",
    "IRQ 165",
    "IRQ 166",
    "IRQ 167",
    "IRQ 168",
    "IRQ 169",
    "IRQ 170",
    "IRQ 171",
    "IRQ 172",
    "IRQ 173",
    "IRQ 174",
    "IRQ 175",
    "IRQ 176",
    "IRQ 177",
    "IRQ 178",
    "IRQ 179",
    "IRQ 180",
    "IRQ 181",
    "IRQ 182",
    "IRQ 183",
    "IRQ 184",
    "IRQ 185",
    "IRQ 186",
    "IRQ 187",
    "IRQ 188",
    "IRQ 189",
    "IRQ 190",
    "IRQ 191",
    "IRQ 192",
    "IRQ 193",
    "IRQ 194",
    "IRQ 195",
    "IRQ 196",
    "IRQ 197",
    "IRQ 198",
    "IRQ 199",
    "IRQ 200",
    "IRQ 201",
    "IRQ 202",
    "IRQ 203",
    "IRQ 204",
    "IRQ 205",
    "IRQ 206",
    "IRQ 207",
    "IRQ 208",
    "IRQ 209",
    "IRQ 210",
    "IRQ 211",
    "IRQ 212",
    "IRQ 213",
    "IRQ 214",
    "IRQ 215",
    "IRQ 216",
    "IRQ 217",
    "IRQ 218",
    "IRQ 219",
    "IRQ 220",
    "IRQ 221",
    "IRQ 222",
    "IRQ 223",
    "IRQ 224",
    "IRQ 225",
    "IRQ 226",
    "IRQ 227",
    "IRQ 228",
    "IRQ 229",
    "IRQ 230",
    "IRQ 231",
    "IRQ 232",
    "IRQ 233",
    "IRQ 234",
    "IRQ 235",
    "IRQ 236",
    "IRQ 237",
    "IRQ 238",
    "IRQ 239",
    "IRQ 240",
    "IRQ 241",
    "IRQ 242",
    "IRQ 243",
    "IRQ 244",
    "IRQ 245",
    "IRQ 246",
    "IRQ 247",
    "IRQ 248",
    "IRQ 249",
    "IRQ 250",
    "IRQ 251",
    "IRQ 252",
    "IRQ 253",
    "IRQ 254",
    "IRQ 255",
    "isr_common:",
    // The interrupted code may have left the direction flag set. Compiled Rust
    // assumes DF = 0 for `rep movs` / `rep stos`; `iretq` restores the old RFLAGS.
    "cld",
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
    "mov rsp, rax",
    ".globl trap_return",
    "trap_return:",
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
    fn irq_stubs();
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

fn kva(addr: u64) -> u64 {
    // Only lift once we are already running in the higher half; the first
    // `init_exceptions` runs before the tables exist.
    let here = kva as *const () as u64;
    if here >= tindr_paging::DIRECT_OFFSET && addr != 0 && addr < tindr_paging::DIRECT_OFFSET {
        addr + tindr_paging::DIRECT_OFFSET
    } else {
        addr
    }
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
    tss.ist[0] = kva(ist.0.as_ptr() as u64) + ist.0.len() as u64;
    // SAFETY: exclusive access on the boot CPU; the NMI stack is only used by vector 2.
    let nmi = unsafe { &*core::ptr::addr_of!(NMI_STACK) };
    tss.ist[1] = kva(nmi.0.as_ptr() as u64) + nmi.0.len() as u64;
    tss.iomap_base = core::mem::size_of::<Tss>() as u16;

    let tss_addr = kva(tss as *mut Tss as u64);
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
    let udev = 0x00AF_F200_0000_FFFF; // user data, DPL 3
    let ucode = 0x00AF_FA00_0000_FFFF; // user code, DPL 3, long
    // SAFETY: exclusive write of the GDT before `lgdt`.
    let gdt = unsafe { &mut *core::ptr::addr_of_mut!(GDT) };
    gdt.0 = [0, code, data, tss_lo, tss_hi, udev, ucode];

    let gdtr = Gdtr {
        limit: (core::mem::size_of::<Gdt>() - 1) as u16,
        base: kva(gdt as *mut Gdt as u64),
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
    let fill = |idt: &mut Idt, i: usize, addr: u64, ist: u8| {
        idt.0[i] = IdtEntry {
            lo: addr as u16,
            selector: GDT_CODE,
            ist,
            flags: 0x8E, // present, interrupt gate, DPL 0
            mid: (addr >> 16) as u16,
            hi: (addr >> 32) as u32,
            reserved: 0,
        };
    };
    for (i, h) in handlers().into_iter().enumerate() {
        let ist = if i as u64 == VEC_DOUBLE_FAULT {
            1
        } else if i == 2 {
            2 // NMI
        } else {
            0
        };
        fill(idt, i, kva(h as *const () as u64), ist);
    }
    const IRQ_STUB: u64 = 15;
    for i in 32..256 {
        // SAFETY: `irq_stubs` is a block of equal-sized thunks, one per vector 32..255.
        let addr = kva(irq_stubs as *const () as u64) + (i as u64 - 32) * IRQ_STUB;
        fill(idt, i, addr, 0);
    }
    let idtr = Idtr {
        limit: (core::mem::size_of::<Idt>() - 1) as u16,
        base: kva(idt as *mut Idt as u64),
    };
    // SAFETY: `idt` is a complete 256-entry table; the LAPIC timer uses vector 0x30.
    unsafe { asm!("lidt [{0}]", in(reg) &idtr, options(nostack)) };
    init_cpu_gs(0);
}

/// Loads the IDT that [`init_exceptions`] filled. Each CPU has its own IDTR.
pub fn load_idt() {
    // SAFETY: `IDT` was filled on the boot CPU and is only read here.
    let idt = unsafe { &*core::ptr::addr_of!(IDT) };
    let idtr = Idtr {
        limit: (core::mem::size_of::<Idt>() - 1) as u16,
        base: kva(idt as *const Idt as u64),
    };
    // SAFETY: the table was filled by the boot CPU and is not moved.
    unsafe { asm!("lidt [{0}]", in(reg) &idtr, options(nostack)) };
}

/// Switches to our page tables, with NXE and write-protect on.
///
/// # Safety
/// `root` is a PML4 that identity-maps the kernel and also maps it at the direct-map
/// offset. `high_root` is unused on x86-64 (one CR3 covers both halves).
pub unsafe fn activate_own_tables(root: u64, _high_root: u64) -> Result<(), &'static str> {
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

pub(super) fn nmi_hits() -> u32 {
    NMI_HITS.load(core::sync::atomic::Ordering::Acquire)
}

pub(super) fn nmi_used_ist() -> Result<(), &'static str> {
    let sp = NMI_SP.load(core::sync::atomic::Ordering::Acquire);
    // SAFETY: the NMI stack is a static the handler just used; we only read its address.
    let nmi = unsafe { &*core::ptr::addr_of!(NMI_STACK) };
    let base = kva(nmi.0.as_ptr() as u64);
    let top = base + nmi.0.len() as u64;
    if sp >= base && sp < top {
        Ok(())
    } else {
        Err("NMI did not run on its IST stack")
    }
}

extern "C" fn isr_handler(frame: &mut TrapFrame) -> *mut TrapFrame {
    if frame.vector == 2 {
        NMI_HITS.fetch_add(1, core::sync::atomic::Ordering::Release);
        NMI_SP.store(
            frame as *mut TrapFrame as u64,
            core::sync::atomic::Ordering::Release,
        );
        return frame;
    }
    if frame.vector == u64::from(super::apic::VEC_SHOOTDOWN) {
        crate::smp::on_shoot_ipi();
        super::apic::eoi();
        return frame;
    }
    if frame.vector == u64::from(super::apic::VEC_RESCHED) {
        crate::paging::on_remote();
        super::apic::arm_local_timer();
        super::apic::eoi();
        let from_user = frame.cs & 3 == 3;
        let reason = if from_user {
            crate::weave::Switch::Preempt
        } else {
            crate::weave::Switch::None
        };
        return crate::weave::maybe_switch(frame as *mut TrapFrame as *mut u8, from_user, reason)
            as *mut TrapFrame;
    }
    if super::apic::handle_irq(frame.vector) {
        let from_user = frame.cs & 3 == 3;
        let reason = if from_user {
            crate::weave::Switch::Preempt
        } else {
            crate::weave::Switch::None
        };
        return crate::weave::maybe_switch(frame as *mut TrapFrame as *mut u8, from_user, reason)
            as *mut TrapFrame;
    }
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
        return frame;
    }
    if frame.cs & 3 == 3 && crate::weave::running() {
        let why = user_fault_why(frame.vector);
        return crate::weave::kill_current(frame as *mut TrapFrame as *mut u8, why)
            as *mut TrapFrame;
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
        Reg {
            name: "cr2",
            value: addr,
        },
        Reg {
            name: "cs",
            value: frame.cs,
        },
        Reg {
            name: "ss",
            value: frame.ss,
        },
    ];
    if frame.vector == VEC_PAGE_FAULT && crate::paging::is_kernel_stack_guard(addr) {
        trap::kernel_stack_guard(addr);
    }
    trap::unexpected(&ExceptionInfo {
        kind,
        vector: frame.vector,
        addr,
        pc: frame.rip,
        regs: &regs,
        pc_label: tindr_gfx::scenes::EXC_PC_X86,
        addr_label: tindr_gfx::scenes::EXC_ADDR_X86,
        esr: None,
        mask_iss: false,
    });
}

fn user_fault_why(vector: u64) -> &'static str {
    match vector {
        0 => "division by zero",
        6 => "undefined instruction",
        13 => "general protection",
        14 => "page fault",
        _ => "exception",
    }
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

/// Preloads the fixture GPRs and writes to a known unmapped address (`test=exception-fault`).
pub fn raise_exception_fault_test() -> ! {
    use tindr_gfx::scenes::EXCEPTION_FAULT_VA;
    // SAFETY: we never return; the store is the page fault the test wants.
    unsafe {
        core::arch::asm!(
            "mov rax, {rax}",
            "mov rbx, {rbx}",
            "mov rcx, {rcx}",
            "mov rdx, {rdx}",
            "mov rsi, {rsi}",
            "mov rdi, {rdi}",
            "mov r9, {r9}",
            "mov r10, {r10}",
            "mov r11, {r11}",
            "mov r12, {r12}",
            "mov r13, {r13}",
            "mov r14, {r14}",
            "mov r15, {r15}",
            "mov r8, {va}",
            "mov byte ptr [r8], 1",
            rax = const 0xA0A0_0000_0000_0001u64,
            rbx = const 0xA0A0_0000_0000_0002u64,
            rcx = const 0xA0A0_0000_0000_0003u64,
            rdx = const 0xA0A0_0000_0000_0004u64,
            rsi = const 0xA0A0_0000_0000_0005u64,
            rdi = const 0xA0A0_0000_0000_0006u64,
            r9 = const 0xA0A0_0000_0000_0009u64,
            r10 = const 0xA0A0_0000_0000_000Au64,
            r11 = const 0xA0A0_0000_0000_000Bu64,
            r12 = const 0xA0A0_0000_0000_000Cu64,
            r13 = const 0xA0A0_0000_0000_000Du64,
            r14 = const 0xA0A0_0000_0000_000Eu64,
            r15 = const 0xA0A0_0000_0000_000Fu64,
            va = const EXCEPTION_FAULT_VA,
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

core::arch::global_asm!(
    ".globl user_memcpy",
    "user_memcpy:",
    "push rbx",
    "mov rbx, rsp",
    "push rdi",
    "push rsi",
    "push rdx",
    "lea rdi, [rip + user_memcpy_fault]",
    "call {arm}",
    "pop rdx",
    "pop rsi",
    "pop rdi",
    "cld",
    "mov rcx, rdx",
    "rep movsb",
    "mov rsp, rbx",
    "pop rbx",
    "xor eax, eax",
    "ret",
    "user_memcpy_fault:",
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
    fn user_memcpy(dst: *mut u8, src: *const u8, len: usize) -> u32;
}

/// Copies `len` bytes. A fault resumes and returns false; the kernel does not stop.
pub fn user_copy(dst: *mut u8, src: *const u8, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    // SAFETY: a fault in the copy is caught by the page-fault hook and resumed.
    let faulted = unsafe { user_memcpy(dst, src, len) } != 0;
    let _ = trap::take();
    !faulted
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

/// Saved callee-saved registers of the kernel test thread, used to leave user mode.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct BootCtx {
    pub rip: u64,
    pub rsp: u64,
    pub rbx: u64,
    pub rbp: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
}

impl BootCtx {
    pub const fn empty() -> Self {
        BootCtx {
            rip: 0,
            rsp: 0,
            rbx: 0,
            rbp: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
        }
    }
}

/// Kernel stack pointer loaded by `syscall_entry` (high alias, empty top).
#[unsafe(no_mangle)]
static mut SYSCALL_KERNEL_RSP: u64 = 0;
/// User RSP stashed by `syscall_entry` until the trap frame is built.
#[unsafe(no_mangle)]
static mut SYSCALL_USER_RSP: u64 = 0;

core::arch::global_asm!(
    ".globl syscall_entry",
    "syscall_entry:",
    "swapgs",
    "mov gs:[8], rsp",
    "mov rsp, gs:[0]",
    "push {user_ss}",
    "push qword ptr gs:[8]",
    "push r11",
    "push {user_cs}",
    "push rcx",
    "push 0",
    "push 0x100",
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
    "call {syscall}",
    // A different frame means the scheduler switched Weaves. That frame may come
    // from an interrupt, with live rcx and r11, so it must leave through `iretq`;
    // `sysretq` is only for the frame this entry built.
    "cmp rax, rsp",
    "jne syscall_by_iret",
    // `sysretq` to a non-canonical RIP faults in kernel mode with the user's
    // stack pointer. Take `iretq` unless the return address is in the low half.
    "mov rcx, [rsp + {rip_off}]",
    "shr rcx, 47",
    "jz syscall_same_frame",
    "syscall_by_iret:",
    "mov rsp, rax",
    "swapgs",
    "jmp trap_return",
    "syscall_same_frame:",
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
    "pop rcx",
    "add rsp, 8",
    "pop r11",
    "mov rsp, [rsp]",
    "swapgs",
    "sysretq",
    user_ss = const USER_SS,
    user_cs = const USER_CS,
    syscall = sym syscall_from_stub,
    rip_off = const offset_of!(TrapFrame, rip),
);

extern "C" fn syscall_from_stub(frame: &mut TrapFrame) -> *mut TrapFrame {
    crate::weave::handle_syscall(frame as *mut TrapFrame as *mut u8) as *mut TrapFrame
}

unsafe extern "C" {
    fn syscall_entry();
    fn trap_return();
}

/// Programs STAR / LSTAR / SFMASK and enables `syscall`.
pub fn init_user_mode() -> Result<(), &'static str> {
    super::fp_enable();
    let lstar = kva(syscall_entry as *const () as u64);
    let star = (0x20u64 << 48) | ((GDT_CODE as u64) << 32);
    let fmask = 0x257FDu64;
    // SAFETY: writing the syscall MSRs at CPL 0; LSTAR is our stub.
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
        efer_lo |= 1; // SCE
        asm!(
            "wrmsr",
            in("ecx") 0xC000_0080u32,
            in("eax") efer_lo,
            in("edx") efer_hi,
            options(nomem, nostack, preserves_flags),
        );
        wrmsr(0xC000_0081, star);
        wrmsr(0xC000_0082, lstar);
        wrmsr(0xC000_0084, fmask);
    }
    Ok(())
}

unsafe fn wrmsr(msr: u32, value: u64) {
    let lo = value as u32;
    let hi = (value >> 32) as u32;
    // SAFETY: caller owns this MSR and the value.
    unsafe {
        asm!(
            "wrmsr",
            in("ecx") msr,
            in("eax") lo,
            in("edx") hi,
            options(nomem, nostack, preserves_flags),
        );
    }
}

/// Sets the privilege-change kernel stack (TSS.RSP0) and the `syscall` stack.
pub fn set_kernel_stack(top: u64) {
    let cpu = crate::smp::cpu_index();
    // SAFETY: this CPU owns its GS slot and, on the boot CPU, the shared TSS.
    // Application processors own `AP_TSS`.
    unsafe {
        if cpu == 0 {
            (*core::ptr::addr_of_mut!(TSS)).rsp[0] = top;
        } else if cpu < 4 {
            (*core::ptr::addr_of_mut!(AP_TSS))[cpu - 1].rsp[0] = top;
        }
        (*core::ptr::addr_of_mut!(CPU_GS))[cpu].kernel_rsp = top;
    }
}

/// Points this CPU's `KERNEL_GS_BASE` at its syscall scratch, and loads its TSS.
pub fn init_cpu_gs(cpu: usize) {
    if cpu >= 4 {
        return;
    }
    // SAFETY: `cpu` is in range, and this CPU is the one installing its GS base.
    let gs = unsafe { core::ptr::addr_of!(CPU_GS[cpu]) as u64 };
    wrmsr_gs(0xC000_0102, gs);
    if cpu == 0 {
        return;
    }
    load_ap_gdt(cpu);
}

fn wrmsr_gs(msr: u32, value: u64) {
    let lo = value as u32;
    let hi = (value >> 32) as u32;
    // SAFETY: KERNEL_GS_BASE is the per-CPU slot this CPU will swap in on syscall.
    unsafe {
        asm!(
            "wrmsr",
            in("ecx") msr,
            in("eax") lo,
            in("edx") hi,
            options(nomem, nostack),
        );
    }
}

fn load_ap_gdt(cpu: usize) {
    let slot = cpu - 1;
    if slot >= 3 {
        return;
    }
    // SAFETY: `slot` selects this AP's TSS, which no other CPU writes.
    let tss = unsafe { &mut (*core::ptr::addr_of_mut!(AP_TSS))[slot] };
    tss.iomap_base = core::mem::size_of::<Tss>() as u16;
    // SAFETY: the boot TSS was filled before any AP starts, and we only copy IST.
    let bsp = unsafe { &*core::ptr::addr_of!(TSS) };
    tss.ist = bsp.ist;
    let tss_addr = kva(tss as *mut Tss as u64);
    let tss_limit = (core::mem::size_of::<Tss>() - 1) as u64;
    let tss_lo = (tss_limit & 0xffff)
        | ((tss_addr & 0xffff) << 16)
        | (((tss_addr >> 16) & 0xff) << 32)
        | (0x89u64 << 40)
        | (((tss_addr >> 24) & 0xff) << 56);
    let tss_hi = tss_addr >> 32;
    let code = 0x00AF_9A00_0000_FFFF;
    let data = 0x00AF_9200_0000_FFFF;
    let udev = 0x00AF_F200_0000_FFFF;
    let ucode = 0x00AF_FA00_0000_FFFF;
    // SAFETY: `slot` selects this AP's GDT, which no other CPU writes.
    let gdt = unsafe { &mut (*core::ptr::addr_of_mut!(AP_GDT))[slot] };
    gdt.0 = [0, code, data, tss_lo, tss_hi, udev, ucode];
    let gdtr = Gdtr {
        limit: (core::mem::size_of::<Gdt>() - 1) as u16,
        base: kva(gdt as *mut Gdt as u64),
    };
    // SAFETY: this AP is the only CPU loading this GDT, and the TSS is its own.
    unsafe {
        asm!(
            "lgdt [{gdtr}]",
            // The trampoline left CS at its own selector. Reload it so an
            // interrupt saves the kernel code selector, not the trampoline one.
            "push {code}",
            "lea {tmp}, [rip + 3f]",
            "push {tmp}",
            "retfq",
            "3:",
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
}

pub fn set_user_sp(_sp: u64) {}

/// True if the kernel is running with the direction flag clear, as compiled code
/// requires. The trap entry must guarantee it whatever user mode left in RFLAGS.
pub fn kernel_df_clear() -> bool {
    let flags: u64;
    // SAFETY: reading RFLAGS through the stack has no side effects.
    unsafe { asm!("pushfq", "pop {0}", out(reg) flags) };
    flags & RFLAGS_DF == 0
}

/// True if the trapped user code had the direction flag set.
pub fn frame_user_df(frame: *mut u8) -> bool {
    // SAFETY: `frame` is a TrapFrame on a kernel stack.
    unsafe { (*(frame as *mut TrapFrame)).rflags & RFLAGS_DF != 0 }
}

const RFLAGS_DF: u64 = 1 << 10;

/// The user stack pointer of the Weave that trapped: the RSP slot of its frame.
pub fn read_user_sp(frame: *mut u8) -> u64 {
    // SAFETY: `frame` is a TrapFrame on a kernel stack.
    unsafe { (*(frame as *mut TrapFrame)).rsp }
}

/// Builds an interrupt-return frame at the top of `kstack_top` for a new Weave.
pub fn build_user_frame(
    kstack_top: u64,
    entry: u64,
    user_sp: u64,
    arg0: u64,
    arg1: u64,
    arg2: u64,
) -> *mut u8 {
    let size = core::mem::size_of::<TrapFrame>() as u64;
    let ptr = (kstack_top - size) as *mut TrapFrame;
    // SAFETY: the kernel stack is exclusive to this Weave and has room for the frame.
    unsafe {
        ptr.write(TrapFrame {
            r15: 0,
            r14: arg2,
            r13: arg1,
            r12: arg0,
            r11: 0,
            r10: 0,
            r9: 0,
            r8: 0,
            rdi: 0,
            rsi: 0,
            rbp: 0,
            rbx: 0,
            rdx: 0,
            rcx: 0,
            rax: 0,
            vector: 0,
            error: 0,
            rip: entry,
            cs: USER_CS,
            rflags: 0x202,
            rsp: user_sp,
            ss: USER_SS,
        });
    }
    ptr as *mut u8
}

/// A kernel-mode frame, used by the idle Weave. `iretq` returns to `entry` at CPL 0.
pub fn build_kernel_frame(kstack_top: u64, entry: u64, stack: u64) -> *mut u8 {
    let size = core::mem::size_of::<TrapFrame>() as u64;
    let ptr = (kstack_top - size) as *mut TrapFrame;
    // SAFETY: `kstack_top` is the top of an exclusive kernel stack with room for the frame.
    unsafe {
        ptr.write(TrapFrame {
            r15: 0,
            r14: 0,
            r13: 0,
            r12: 0,
            r11: 0,
            r10: 0,
            r9: 0,
            r8: 0,
            rdi: 0,
            rsi: 0,
            rbp: 0,
            rbx: 0,
            rdx: 0,
            rcx: 0,
            rax: 0,
            vector: 0,
            error: 0,
            rip: entry,
            cs: GDT_CODE as u64,
            rflags: 0x202,
            rsp: stack,
            ss: GDT_DATA as u64,
        });
    }
    ptr as *mut u8
}

pub fn syscall_args(frame: *mut u8) -> (u64, u64, u64, u64) {
    // SAFETY: `frame` is a TrapFrame on a kernel stack.
    let f = unsafe { &*(frame as *mut TrapFrame) };
    (f.rax, f.rdi, f.rsi, f.rdx)
}

/// Fourth syscall argument (r10; rcx is clobbered by `syscall`).
pub fn syscall_arg3(frame: *mut u8) -> u64 {
    // SAFETY: `frame` is a TrapFrame on a kernel stack.
    unsafe { (*(frame as *mut TrapFrame)).r10 }
}

pub fn set_syscall_result(frame: *mut u8, value: u64) {
    // SAFETY: same as `syscall_args`.
    unsafe { (*(frame as *mut TrapFrame)).rax = value };
}

/// Saves the boot context and jumps into a user trap frame (`trap_return`). Returns
/// whether the callee-saved registers came back intact when `resume_boot` returned here.
///
/// # Safety
/// `frame` is a valid TrapFrame on a kernel stack; `boot` is exclusively owned.
pub unsafe fn capture_boot_and_enter(frame: *mut u8, boot: *mut BootCtx) -> bool {
    let restored: u64;
    // SAFETY: per the function contract; `trap_return` expects the frame at RSP.
    unsafe {
        asm!(
            // Park the caller's callee-saved registers on the stack and put known
            // values in their place, so that the return through `resume_boot` can be
            // checked: every one of them must come back holding its canary.
            "push rbx",
            "push r12",
            "push r13",
            "push r14",
            "push r15",
            "mov rbx, {c} + 1",
            "mov r12, {c} + 2",
            "mov r13, {c} + 3",
            "mov r14, {c} + 4",
            "mov r15, {c} + 5",
            "lea rax, [rip + 2f]",
            "mov [rdi], rax",
            "mov [rdi + 8], rsp",
            "mov [rdi + 16], rbx",
            "mov [rdi + 24], rbp",
            "mov [rdi + 32], r12",
            "mov [rdi + 40], r13",
            "mov [rdi + 48], r14",
            "mov [rdi + 56], r15",
            "mov rsp, rsi",
            "jmp rdx",
            "2:",
            "xor eax, eax",
            "cmp rbx, {c} + 1",
            "jne 3f",
            "cmp r12, {c} + 2",
            "jne 3f",
            "cmp r13, {c} + 3",
            "jne 3f",
            "cmp r14, {c} + 4",
            "jne 3f",
            "cmp r15, {c} + 5",
            "jne 3f",
            "mov eax, 1",
            "3:",
            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbx",
            c = const BOOT_CANARY,
            in("rdi") boot,
            in("rsi") frame,
            in("rdx") trap_return,
            lateout("rax") restored,
            // Control comes back at `2:` from `resume_boot`, out of a trap handler:
            // only RSP and the callee-saved registers are as we left them, so every
            // caller-saved register is clobbered.
            clobber_abi("C"),
        );
    }
    restored == 1
}

/// Base of the values parked in the callee-saved registers while Weaves run.
const BOOT_CANARY: u64 = 0x5EED_1000;

/// Restores the boot context saved by [`capture_boot_and_enter`].
///
/// # Safety
/// `boot` was written by a matching `capture_boot_and_enter` on this CPU.
pub unsafe fn resume_boot(boot: *mut BootCtx) -> ! {
    // SAFETY: per the function contract.
    unsafe {
        asm!(
            // A fixed scratch register: the block overwrites every callee-saved
            // register, so the operand must not be allocated to one.
            "mov rbx, [rdi + 16]",
            "mov rbp, [rdi + 24]",
            "mov r12, [rdi + 32]",
            "mov r13, [rdi + 40]",
            "mov r14, [rdi + 48]",
            "mov r15, [rdi + 56]",
            "mov rsp, [rdi + 8]",
            "jmp [rdi]",
            in("rdi") boot,
            options(noreturn),
        );
    }
}
