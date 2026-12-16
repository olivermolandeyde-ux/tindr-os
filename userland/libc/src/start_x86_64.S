// SPDX-License-Identifier: Apache-2.0
// C runtime start for x86-64. The kernel enters with arg0..arg2 in r12..r14;
// the C program uses int main(void). Exit code goes to exit().
.global _start
.type _start, @function
_start:
    xorl %ebp, %ebp
    andq $-16, %rsp
    call main
    movl %eax, %edi
    call exit
1:
    jmp 1b
