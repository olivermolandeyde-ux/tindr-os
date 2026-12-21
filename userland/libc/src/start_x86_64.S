// SPDX-License-Identifier: Apache-2.0
// C runtime start for x86-64. The kernel enters with arg0..arg2 in r12..r14;
// zelqa_c_start sets up argv/stdin/stdout and calls main(argc, argv).
.global _start
.type _start, @function
_start:
    xorl %ebp, %ebp
    andq $-16, %rsp
    movq %r12, %rdi
    movq %r13, %rsi
    movq %r14, %rdx
    call zelqa_c_start
1:
    jmp 1b
