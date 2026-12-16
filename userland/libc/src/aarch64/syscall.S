// SPDX-License-Identifier: Apache-2.0
// long zelqa_syscall(n, a, b, c, d): the ZELQA syscall ABI puts the number in
// x8, arguments in x0..x3, and returns in x0.
.global zelqa_syscall
.type zelqa_syscall, %function
zelqa_syscall:
    mov x8, x0
    mov x0, x1
    mov x1, x2
    mov x2, x3
    mov x3, x4
    svc #0
    ret
