// SPDX-License-Identifier: Apache-2.0
// long tindr_syscall(n, a, b, c, d): the Tindr syscall ABI puts the number in
// rax, arguments in rdi/rsi/rdx/r10, and returns in rax.
.global tindr_syscall
.type tindr_syscall, @function
tindr_syscall:
    movq %rdi, %rax
    movq %rsi, %rdi
    movq %rdx, %rsi
    movq %rcx, %rdx
    movq %r8, %r10
    syscall
    ret
