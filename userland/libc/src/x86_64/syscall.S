// SPDX-License-Identifier: Apache-2.0
// long zelqa_syscall(n, a, b, c, d): the ZELQA syscall ABI puts the number in
// rax, arguments in rdi/rsi/rdx/r10, and returns in rax.
.global zelqa_syscall
.type zelqa_syscall, @function
zelqa_syscall:
    movq %rdi, %rax
    movq %rsi, %rdi
    movq %rdx, %rsi
    movq %rcx, %rdx
    movq %r8, %r10
    syscall
    ret
