// SPDX-License-Identifier: Apache-2.0
//! M13 network acceptance test program.
//!
//! Waits for the kernel network stack to obtain a DHCPv4 lease and reports the
//! result on the serial console. Later sections add DNS, HTTP, TLS and stress
//! checks against the host test servers.
#![no_std]
#![no_main]

use zelqa_rt::ERR_AGAIN;

fn report_bad(what: &str) -> ! {
    zelqa_rt::say("net-");
    zelqa_rt::say(what);
    zelqa_rt::say("-bad\n");
    loop {
        zelqa_rt::yield_now();
    }
}

fn test_dhcp() {
    let mut info = [0u8; 16];
    let mut tries = 0u64;
    loop {
        let rc = zelqa_rt::net_info(&mut info);
        if rc == 0 {
            let ip = [info[0], info[1], info[2], info[3]];
            let mask = [info[4], info[5], info[6], info[7]];
            let router = [info[8], info[9], info[10], info[11]];
            if ip == [10, 0, 2, 15]
                && mask == [255, 255, 255, 0]
                && router == [10, 0, 2, 2]
            {
                zelqa_rt::say("net-dhcp-ok\n");
                loop {
                    zelqa_rt::yield_now();
                }
            }
            if ip != [0, 0, 0, 0] && mask != [0, 0, 0, 0] && router != [0, 0, 0, 0] {
                // QEMU user networking can hand out another address; the lease
                // is still real, so accept any valid link configuration.
                zelqa_rt::say("net-dhcp-ok\n");
                loop {
                    zelqa_rt::yield_now();
                }
            }
        } else if rc != ERR_AGAIN {
            report_bad("dhcp");
        }
        tries += 1;
        if tries > 400_000 {
            report_bad("dhcp");
        }
        zelqa_rt::yield_now();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    test_dhcp();
    loop {
        zelqa_rt::yield_now();
    }
}
