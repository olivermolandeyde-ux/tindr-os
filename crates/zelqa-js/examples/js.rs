// SPDX-License-Identifier: Apache-2.0
//! Runs scripts on the host: `cargo run --release -p zelqa-js --example js -- file.js`.

use zelqa_js::{Fault, Host, Vm};

struct Here;

impl Host for Here {
    fn now(&mut self) -> f64 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.map_or(0.0, |d| d.as_secs_f64() * 1000.0)
    }
    fn say(&mut self, _: &str, text: &str) {
        println!("{text}");
    }
}

fn run() -> i32 {
    let mut vm = Vm::new(Box::new(Here));
    for path in std::env::args().skip(1) {
        let src = match std::fs::read_to_string(&path) {
            Ok(src) => src,
            Err(why) => {
                eprintln!("{path}: {why}");
                return 2;
            }
        };
        let got = vm.run_script(&src, &path).and_then(|_| vm.run_jobs());
        match got {
            Ok(()) => {}
            Err(Fault::Throw(v) | Fault::Return(v)) => {
                println!("Uncaught {}", zelqa_js::inspect(&mut vm, &v, 0));
                return 1;
            }
            Err(Fault::Stop(why)) => {
                println!("Stopped: {why}");
                return 1;
            }
        }
    }
    0
}

fn main() {
    let thread = std::thread::Builder::new()
        .stack_size(
            std::env::var("STACK")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(256 << 10)
                << 10,
        )
        .spawn(run);
    let code = thread.ok().and_then(|t| t.join().ok()).unwrap_or(3);
    std::process::exit(code);
}
