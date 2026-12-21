/* SPDX-License-Identifier: Apache-2.0 */
/* C runtime entry: receives ZELQA's arg0..arg2, reads the NUL-separated
   command line for argv, and calls main(argc, argv). */
#include <stdlib.h>
#include <zelqa.h>

int zelqa_stdin_pipe;
int zelqa_stdout_pipe;

static char cmd_buf[256];
static char *arg_vec[32];
static int arg_count;
static char **arg_list = arg_vec;

extern int main(int argc, char **argv);

static void parse_command_line(void) {
    long n = zelqa_syscall(
        SYS_CMDLINE,
        (unsigned long)cmd_buf,
        sizeof(cmd_buf) - 1,
        0,
        0
    );
    if (n <= 0) {
        arg_count = 0;
        return;
    }
    cmd_buf[n] = 0;
    long i = 0;
    while (i < n && arg_count < 31) {
        arg_vec[arg_count++] = &cmd_buf[i];
        while (i < n && cmd_buf[i] != 0) {
            i++;
        }
        if (i < n) {
            cmd_buf[i] = 0;
            i++;
        }
    }
    arg_vec[arg_count] = 0;
}

void zelqa_c_start(unsigned long a0, unsigned long a1, unsigned long a2) {
    (void)a2;
    zelqa_stdin_pipe = (int)a0;
    zelqa_stdout_pipe = (int)a1;
    parse_command_line();
    int rc = main(arg_count, arg_list);
    exit(rc);
}
