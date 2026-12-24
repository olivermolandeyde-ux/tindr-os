// SPDX-License-Identifier: Apache-2.0
//! What runs on the machine, as text the system app reads. The kernel answers only the
//! Task the display let look, so for every other app these are empty.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use core::sync::atomic::{AtomicU64, Ordering};
use zelqa_rt::{TASK_RECORD, say, task_list};

/// The most Tasks listed.
const MOST: usize = 64;

/// The contract's numbers: 0 work done in nanoseconds, 1 processors, 2 memory in use,
/// 3 memory in all. 0 for who may not know.
pub fn usage(what: i32) -> i64 {
    let Some(u) = zelqa_rt::usage() else {
        return 0;
    };
    let number = match what {
        0 => u.busy_ns,
        1 => u.cpus,
        2 => u.memory,
        3 => u.memory_total,
        _ => 0,
    };
    i64::try_from(number).unwrap_or(i64::MAX)
}

/// A line for each Task: `id;name;argument;memory;processor time`.
pub fn processes() -> String {
    let mut records = vec![0u8; MOST * TASK_RECORD];
    let count = task_list(&mut records);
    let mut out = String::new();
    if count > MOST as u64 {
        return out;
    }
    // Said when the number changes, for the test that cannot compare live numbers.
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.swap(count, Ordering::Relaxed) != count {
        say(&format!("app: the system app sees {count} tasks\n"));
    }
    for record in records.chunks(TASK_RECORD).take(count as usize) {
        let number = |at: usize| {
            record[at..at + 4]
                .try_into()
                .map_or(0, u32::from_le_bytes)
        };
        let long = |at: usize| {
            record[at..at + 8]
                .try_into()
                .map_or(0, u64::from_le_bytes)
        };
        let name = &record[32..];
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        let name = core::str::from_utf8(&name[..end]).unwrap_or("?");
        out.push_str(&format!(
            "{};{name};{};{};{}\n",
            number(0),
            number(8),
            long(16),
            long(24)
        ));
    }
    out
}
