// SPDX-License-Identifier: Apache-2.0
//! The long run: every app of the dock is opened and ended, round after round, on one
//! running system. It fails when the system panics, when a driver or a service falls,
//! or when the memory in use grows.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use zelqa_desktop::AppId;

use crate::qmp::Qmp;

/// Seconds to go on for; at 0, [`ROUNDS`] rounds as in the test set.
pub static LIMIT_S: AtomicU64 = AtomicU64::new(0);
const ROUNDS: usize = 3;
/// The most the running desktop may use, in MB (the second promise of part 7).
const MOST_MB: u64 = 150;
/// How much more may be in use at the end than after the first round, in MB.
const MAY_GROW: u64 = 8;
const APPS: [AppId; 8] = [
    AppId::Files,
    AppId::Terminal,
    AppId::Editor,
    AppId::Images,
    AppId::Monitor,
    AppId::Calculator,
    AppId::Settings,
    AppId::Browser,
];
const ENDED: &str = "display: an app ended, ";

fn log(serial: &Path) -> Result<String, String> {
    let bytes = std::fs::read(serial).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What in the log says that something has gone wrong, if anything does.
fn trouble(log: &str) -> Option<&str> {
    log.lines().find(|line| {
        line.contains("KERNEL PANIC")
            || (line.starts_with("hearth: ") && line.contains(" exited status "))
    })
}

/// The memory in use, in MB, each time an app has ended.
fn memory(log: &str) -> Vec<u64> {
    log.lines()
        .filter_map(|line| line.trim().strip_prefix(ENDED))
        .filter_map(|rest| rest.split(' ').next()?.parse().ok())
        .collect()
}

/// The screen as the loader found it.
fn screen(log: &str) -> Option<(i32, i32)> {
    let line = log.lines().find_map(|l| l.strip_prefix("screen: "))?;
    let (w, h) = line.split([' ', ',']).next()?.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Whether the running system has used more than the promise allows.
fn too_much(samples: &[u64]) -> Result<(), String> {
    match samples.iter().max() {
        Some(&most) if most >= MOST_MB => {
            Err(format!("{most} MB in use, which is not under {MOST_MB} MB"))
        }
        _ => Ok(()),
    }
}

/// Whether the last round uses much more than the second: the first fills what is kept.
fn grew(samples: &[u64]) -> Result<(), String> {
    let round = APPS.len();
    if samples.len() < 3 * round {
        return Ok(());
    }
    let average = |part: &[u64]| part.iter().sum::<u64>() / part.len() as u64;
    let early = average(&samples[round..2 * round]);
    let late = average(&samples[samples.len() - round..]);
    match late > early + MAY_GROW {
        true => Err(format!("memory in use grew from {early} MB to {late} MB")),
        false => Ok(()),
    }
}

fn event(q: &mut Qmp, events: &str) -> Result<(), String> {
    q.execute(
        "input-send-event",
        Some(&format!(r#"{{"events":[{events}]}}"#)),
    )?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

fn key(code: &str, down: bool) -> String {
    format!(r#"{{"type":"key","data":{{"down":{down},"key":{{"type":"qcode","data":"{code}"}}}}}}"#)
}

pub fn run(sock: &Path, serial: &Path) -> Result<(), String> {
    // The desktop must be there and have drawn itself before it is clicked.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !log(serial)?.contains("display: desktop ready") {
        if Instant::now() > deadline {
            return Err("the desktop never came".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_secs(5));
    let (width, height) = screen(&log(serial)?).ok_or("no screen size in the log")?;
    let seconds = LIMIT_S.load(Ordering::Relaxed);
    let limit = (seconds > 0).then(|| Duration::from_secs(seconds));
    let mut q = Qmp::connect(sock, Duration::from_secs(10))?;
    let mut at = (width / 2, height / 2);
    let started = Instant::now();
    let (mut rounds, mut ended) = (0usize, 0usize);
    loop {
        for app in APPS {
            let to = crate::scenes::dock_button(app, width, height);
            event(
                &mut q,
                &format!(
                    r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                    to.0 - at.0,
                    to.1 - at.1
                ),
            )?;
            at = to;
            for down in [true, false] {
                let button =
                    format!(r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#);
                event(&mut q, &button)?;
            }
            // The process has to start and draw before it is ended.
            std::thread::sleep(Duration::from_secs(4));
            let held = [("ctrl", true), ("shift", true), ("esc", true)];
            let freed = [("esc", false), ("shift", false), ("ctrl", false)];
            for (code, down) in held.into_iter().chain(freed) {
                event(&mut q, &key(code, down))?;
            }
            ended += 1;
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let now = log(serial)?;
                if let Some(line) = trouble(&now) {
                    return Err(format!("round {}, {}: {line}", rounds + 1, app.title()));
                }
                if memory(&now).len() >= ended {
                    break;
                }
                if Instant::now() > deadline {
                    let title = app.title();
                    return Err(format!("round {}: {title} did not end", rounds + 1));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        rounds += 1;
        let samples = memory(&log(serial)?);
        println!(
            "endurance: round {rounds}, {} MB in use, {} s gone",
            samples.last().copied().unwrap_or(0),
            started.elapsed().as_secs()
        );
        grew(&samples)?;
        too_much(&samples)?;
        let done = match limit {
            Some(limit) => started.elapsed() >= limit,
            None => rounds >= ROUNDS,
        };
        if done {
            println!("endurance: OK after {rounds} rounds, {ended} apps ended");
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_a_fallen_service_and_growing_memory_are_seen() {
        assert_eq!(trouble("a\nexit: task 3 (varde.elf) status 0\n"), None);
        assert!(trouble("x\n!!! KERNEL PANIC: oh\n").is_some());
        assert!(trouble("hearth: audio exited status 1\n").is_some());
        let said = "display: an app ended, 90 MB in use\n\ndisplay: an app ended, 91 MB in use\n";
        assert_eq!(memory(said), [90, 91]);
        assert_eq!(
            screen("a\nscreen: 1024x768, boot screen drawn\n"),
            Some((1024, 768))
        );
        let mut samples = vec![90; 24];
        assert!(grew(&samples).is_ok());
        samples[16..].fill(99);
        assert!(grew(&samples).is_err());
        assert!(too_much(&samples).is_ok());
        assert!(too_much(&[90, 150, 90]).is_err());
        // Too little to tell by.
        assert!(grew(&samples[..20]).is_ok());
    }
}
