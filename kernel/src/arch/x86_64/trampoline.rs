// SPDX-License-Identifier: Apache-2.0
//! Real-mode trampoline for application processors. It is copied to physical
//! page `0x8000`, which stays reserved, and SIPI starts the CPU there.

const PM32: usize = 0x40;
const LM64: usize = 0x90;
const GDT: usize = 0x100;
const GDTR: usize = 0x140;
const CR3: usize = 0x150;
const STACK: usize = 0x158;
const ENTRY: usize = 0x160;

/// Builds a 4 KiB trampoline. `cr3` must fit in 32 bits (the page tables live in
/// the low RAM QEMU gives a 512 MiB guest). `entry` and `stack` are higher-half
/// addresses the CPU jumps to after it turns paging on.
pub fn build(
    base: u64,
    cr3: u64,
    stack: u64,
    entry: u64,
    cpu: u64,
) -> Result<[u8; 4096], &'static str> {
    if cr3 > u64::from(u32::MAX) || base > u64::from(u32::MAX) || !base.is_multiple_of(4096) {
        return Err("trampoline is not a 32-bit page");
    }
    let mut page = [0u8; 4096];
    let base = base as u32;

    // 16-bit: a flat real-mode setup, then a 32-bit far jump into protected mode.
    let code16: &[u8] = &[
        0xFA, // cli
        0x31, 0xC0, // xor ax, ax
        0x8E, 0xD8, // mov ds, ax
        0x8E, 0xC0, // mov es, ax
        0x8E, 0xD0, // mov ss, ax
        0xBC, 0x00, 0x70, // mov sp, 0x7000
        0x66, 0x0F, 0x01, 0x16, // lgdt [abs] (32-bit base)
    ];
    page[..code16.len()].copy_from_slice(code16);
    let mut at = code16.len();
    put_u16(&mut page, &mut at, (base as usize + GDTR) as u16);
    // mov eax, cr0; or al, 1; mov cr0, eax
    put(
        &mut page,
        &mut at,
        &[0x0F, 0x20, 0xC0, 0x0C, 0x01, 0x0F, 0x22, 0xC0],
    );
    // 32-bit far jump: 66 EA offset32 selector16
    put(&mut page, &mut at, &[0x66, 0xEA]);
    put_u32(&mut page, &mut at, base + PM32 as u32);
    put_u16(&mut page, &mut at, 0x08);

    at = PM32;
    // 32-bit: PAE, CR3, EFER.LME, paging, far jump to 64-bit code.
    put(
        &mut page,
        &mut at,
        &[
            0x66, 0xB8, 0x10, 0x00, // mov ax, 0x10
            0x8E, 0xD8, // mov ds, ax
            0x8E, 0xC0, // mov es, ax
            0x8E, 0xD0, // mov ss, ax
            0x0F, 0x20, 0xE0, // mov eax, cr4
            0x83, 0xC8, 0x20, // or eax, 1<<5
            0x0F, 0x22, 0xE0, // mov cr4, eax
            0xB8, // mov eax, imm32 (CR3, patched below)
        ],
    );
    let cr3_at = at;
    put_u32(&mut page, &mut at, 0);
    put(
        &mut page,
        &mut at,
        &[
            0x0F, 0x22, 0xD8, // mov cr3, eax
            0xB9, 0x80, 0x00, 0x00, 0xC0, // mov ecx, EFER
            0x0F, 0x32, // rdmsr
            0x0D, 0x00, 0x09, 0x00, 0x00, // or eax, LME|NXE
            0x0F, 0x30, // wrmsr
            0x0F, 0x20, 0xC0, // mov eax, cr0
            0x0D, 0x00, 0x00, 0x00, 0x80, // or eax, PG
            0x0F, 0x22, 0xC0, // mov cr0, eax
            0xEA, // far jump
        ],
    );
    put_u32(&mut page, &mut at, base + LM64 as u32);
    put_u16(&mut page, &mut at, 0x18);
    if at > LM64 {
        return Err("trampoline protected-mode code overlaps the long-mode stub");
    }

    at = LM64;
    // 64-bit: load this CPU's stack and index, then jump to the kernel entry.
    // The index is an immediate so a later boot cannot retarget this stub.
    put(
        &mut page,
        &mut at,
        &[
            0x66, 0xB8, 0x20, 0x00, // mov ax, 0x20
            0x8E, 0xD8, 0x8E, 0xC0, 0x8E, 0xD0, // ds, es, ss
            0x48, 0xBC, // movabs rsp, imm64
        ],
    );
    put(&mut page, &mut at, &stack.to_le_bytes());
    put(&mut page, &mut at, &[0x48, 0xBF]); // movabs rdi, imm64 (cpu)
    put(&mut page, &mut at, &cpu.to_le_bytes());
    put(&mut page, &mut at, &[0x48, 0xB8]); // movabs rax, imm64
    put(&mut page, &mut at, &entry.to_le_bytes());
    put(&mut page, &mut at, &[0xFF, 0xE0]); // jmp rax
    if at > GDT {
        return Err("trampoline long-mode code overlaps its GDT");
    }

    // GDT: null, 32-bit code, 32-bit data, 64-bit code, 64-bit data.
    let gdt = [
        0u64,
        0x00CF_9A00_0000_FFFF,
        0x00CF_9200_0000_FFFF,
        0x00AF_9A00_0000_FFFF,
        0x00AF_9200_0000_FFFF,
    ];
    for (i, entry) in gdt.iter().enumerate() {
        page[GDT + i * 8..GDT + i * 8 + 8].copy_from_slice(&entry.to_le_bytes());
    }
    let gdt_base = base + GDT as u32;
    page[GDTR] = ((gdt.len() * 8 - 1) as u16).to_le_bytes()[0];
    page[GDTR + 1] = ((gdt.len() * 8 - 1) as u16).to_le_bytes()[1];
    page[GDTR + 2..GDTR + 6].copy_from_slice(&gdt_base.to_le_bytes());

    page[cr3_at..cr3_at + 4].copy_from_slice(&(cr3 as u32).to_le_bytes());
    page[CR3..CR3 + 4].copy_from_slice(&(cr3 as u32).to_le_bytes());
    page[STACK..STACK + 8].copy_from_slice(&stack.to_le_bytes());
    page[ENTRY..ENTRY + 8].copy_from_slice(&entry.to_le_bytes());
    Ok(page)
}

fn put(page: &mut [u8], at: &mut usize, bytes: &[u8]) {
    page[*at..*at + bytes.len()].copy_from_slice(bytes);
    *at += bytes.len();
}

fn put_u16(page: &mut [u8], at: &mut usize, value: u16) {
    put(page, at, &value.to_le_bytes());
}

fn put_u32(page: &mut [u8], at: &mut usize, value: u32) {
    put(page, at, &value.to_le_bytes());
}
