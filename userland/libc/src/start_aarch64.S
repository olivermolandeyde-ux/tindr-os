// SPDX-License-Identifier: Apache-2.0
// C runtime start for AArch64. The kernel enters with arg0..arg2 in x19..x21;
// the C program uses int main(void). Exit code is in w0.
.global _start
.type _start, %function
_start:
    bl main
    bl exit
1:
    b 1b
