// SPDX-License-Identifier: Apache-2.0
//! `surfy <sites> <data> [address]`: serves the search page at once from what was read
//! before, and reads the sites anew every day.

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use surfy::crawl::{Limits, crawl};
use surfy::index::Index;

const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [sites, data, rest @ ..] = args.as_slice() else {
        eprintln!("usage: surfy <file with one address a line> <data file> [0.0.0.0:8088]");
        std::process::exit(2);
    };
    let listen = rest.first().map_or("0.0.0.0:8088", String::as_str);
    let data = PathBuf::from(data);
    let index = Arc::new(RwLock::new(Index::load(&data).unwrap_or_default()));
    let listener = match TcpListener::bind(listen) {
        Ok(listener) => listener,
        Err(why) => {
            eprintln!("surfy: cannot listen on {listen}: {why}");
            std::process::exit(1);
        }
    };
    let (sites, shared) = (PathBuf::from(sites), index.clone());
    std::thread::spawn(move || {
        loop {
            // Read anew each round, so that the list can be changed without a restart.
            let starts: Vec<String> = std::fs::read_to_string(&sites)
                .unwrap_or_default()
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string)
                .collect();
            let limits = Limits {
                pages_per_site: 400,
                delay: Duration::from_secs(2),
                publish_every: 50,
                local: false,
            };
            // A long round is searchable as it goes, once it has more than what is
            // served: a first round need not be waited out.
            let found = crawl(
                &starts,
                limits,
                &mut |line| println!("{line}"),
                &mut |index| {
                    let served = shared.read().unwrap_or_else(|e| e.into_inner()).len();
                    if index.len() <= served {
                        return;
                    }
                    match index.save(&data).and_then(|()| Index::load(&data)) {
                        Ok(copy) => *shared.write().unwrap_or_else(|e| e.into_inner()) = copy,
                        Err(why) => eprintln!("surfy: cannot save: {why}"),
                    }
                },
            );
            println!("surfy: read {} pages", found.len());
            // A round that found nothing keeps what was there.
            if !found.is_empty() {
                if let Err(why) = found.save(&data) {
                    eprintln!("surfy: cannot save: {why}");
                }
                *shared.write().unwrap_or_else(|e| e.into_inner()) = found;
            }
            std::thread::sleep(EVERY);
        }
    });
    println!("surfy: listening on {listen}");
    surfy::server::serve(listener, index);
}
