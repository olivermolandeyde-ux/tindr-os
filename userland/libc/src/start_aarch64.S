// SPDX-License-Identifier: Apache-2.0
// C runtime start for AArch64. The kernel enters with arg0..arg2 in x19..x21;
// zelqa_c_start sets up argv/stdin/stdout and calls main(argc, argv).
.global _start
.type _start, %function
_start:
    mov x0, x19
    mov x1, x20
    mov x2, x21
    bl zelqa_c_start
1:
    b 1b
