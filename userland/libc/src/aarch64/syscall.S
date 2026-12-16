// SPDX-License-Identifier: Apache-2.0
// long tindr_syscall(n, a, b, c, d): the Tindr syscall ABI puts the number in
// x8, arguments in x0..x3, and returns in x0.
.global tindr_syscall
.type tindr_syscall, %function
tindr_syscall:
    mov x8, x0
    mov x0, x1
    mov x1, x2
    mov x2, x3
    mov x3, x4
    svc #0
    ret
