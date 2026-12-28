// SPDX-License-Identifier: Apache-2.0
//! Launching QEMU headless, watching the serial console for result markers, and enforcing
//! timeouts. QEMU processes started here are always reaped: on success, failure or timeout.

use crate::arch::{Accel, Arch};
use crate::serial::{LineDecoder, Marker, parse_marker};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Everything needed to boot one ESP image.
#[derive(Debug, Clone)]
pub struct Launch {
    pub arch: Arch,
    pub accel: Accel,
    pub esp: PathBuf,
    pub vars: PathBuf,
    pub qmp: Option<PathBuf>,
    pub headless: bool,
    /// Give the machine ACPI tables (false: device tree only).
    pub acpi: bool,
    /// Connect a serial port to stdout (false: the machine has no serial port at all on x86;
    /// on AArch64 the always-present PL011 is left unconnected).
    pub serial: bool,
    /// Extra QEMU arguments (M7: the small raw disk for the driver tests).
    pub extra_args: Vec<String>,
    /// Replaces the default `-cpu` model (M14: AArch64 PAN needs an ARMv8.1 CPU).
    pub cpu: Option<String>,
}

impl Launch {
    pub fn command(&self) -> Result<Command, String> {
        let fw = self.arch.firmware()?;
        std::fs::copy(&fw.vars, &self.vars)
            .map_err(|e| format!("copy {} -> {}: {e}", fw.vars.display(), self.vars.display()))?;
        let mut c = Command::new(self.arch.qemu_binary());
        let mut machine_args = self.arch.machine_args(self.accel, self.acpi);
        if let Some(cpu) = &self.cpu
            && let Some(pos) = machine_args.iter().position(|a| a == "-cpu")
        {
            machine_args[pos + 1] = cpu.clone();
        }
        c.args(machine_args);
        c.args(["-nodefaults", "-no-reboot", "-monitor", "none", "-serial"]);
        c.arg(if self.serial { "stdio" } else { "none" });
        c.arg("-drive").arg(format!(
            "if=pflash,format=raw,unit=0,readonly=on,file={}",
            fw.code.display()
        ));
        c.arg("-drive").arg(format!(
            "if=pflash,format=raw,unit=1,file={}",
            self.vars.display()
        ));
        c.arg("-drive")
            // No image locking: every test has its own image and the runner is its only
            // user. On macOS a just-rewritten image is sometimes still locked for a moment
            // (seen once in 150 stress runs), and QEMU then exits before the guest starts.
            .arg(format!(
                "if=virtio,format=raw,file.locking=off,file={}",
                self.esp.display()
            ));
        match self.arch {
            Arch::X86_64 => c.args(["-device", "VGA"]),
            Arch::Aarch64 => c.args(["-device", "ramfb"]),
        };
        if self.headless {
            c.args(["-display", "none"]);
        }
        if let Some(q) = &self.qmp {
            let _ = std::fs::remove_file(q);
            c.arg("-qmp")
                .arg(format!("unix:{},server=on,wait=off", q.display()));
        }
        c.args(&self.extra_args);
        Ok(c)
    }
}

/// Outcome of one automated QEMU test run.
#[derive(Debug)]
pub struct Outcome {
    pub passed: bool,
    pub summary: String,
    pub elapsed: Duration,
    pub log: Vec<String>,
    /// Process id of the guest process (already reaped when the outcome is returned).
    /// Read by the runner's own tests to prove the process is gone.
    #[cfg_attr(not(test), allow(dead_code))]
    pub pid: u32,
    /// Accelerator the run actually used (`None` for non-QEMU commands in tests).
    pub accel: Option<Accel>,
}

/// Kills and reaps a child process; safe to call on an already-exited child.
pub fn reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

enum Event {
    Line(String),
    InputReady(&'static [u8]),
    Closed,
}

/// Sends one key press or release with a small gap so the guest queue drains.
fn inject_key(q: &mut crate::qmp::Qmp, key: &str, down: bool) {
    let arg = format!(
        r#"{{"events":[{{"type":"key","data":{{"down":{down},"key":{{"type":"qcode","data":"{key}"}}}}}}]}}"#
    );
    if let Err(e) = q.execute("input-send-event", Some(&arg)) {
        eprintln!("driver-input: {e}");
    }
    // Several keys can be in flight in the guest queue; give the driver time
    // to drain each one before the next arrives.
    std::thread::sleep(Duration::from_millis(250));
}

/// Injects Norwegian-layout key presses (a, ø, æ, å and Shift+æ) and a relative
/// mouse movement through QMP. The physical qcodes are the keys a Norwegian
/// keyboard labels ø (semicolon), æ (apostrophe) and å (bracket_left).
fn inject_input(qmp: &Path) {
    for _ in 0..50 {
        let Ok(mut q) = crate::qmp::Qmp::connect(qmp, Duration::from_secs(5)) else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        for key in ["a", "semicolon", "apostrophe", "bracket_left"] {
            inject_key(&mut q, key, true);
            inject_key(&mut q, key, false);
        }
        inject_key(&mut q, "shift", true);
        inject_key(&mut q, "apostrophe", true);
        inject_key(&mut q, "apostrophe", false);
        inject_key(&mut q, "shift", false);
        let rel = r#"{"events":[{"type":"rel","data":{"axis":"x","value":17}}]}"#;
        if let Err(e) = q.execute("input-send-event", Some(rel)) {
            eprintln!("driver-input: {e}");
        }
        return;
    }
}

/// Waits until the screen equals `golden`; the error says how it last differed.
fn wait_screen(sock: &Path, png: &Path, golden: &Golden) -> Result<(i32, i32), String> {
    let strict = Golden {
        bless: false,
        ..golden.clone()
    };
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        let seen = capture_screen(sock, png).and_then(|img| {
            strict.check(&img)?;
            Ok((img.width as i32, img.height as i32))
        });
        match seen {
            Ok(size) => return Ok(size),
            Err(why) if Instant::now() >= deadline => return Err(why),
            Err(_) => std::thread::sleep(SCREEN_POLL),
        }
    }
}

/// One key going down or up, as QMP's `input-send-event` takes it.
fn key_event(key: &str, down: bool) -> String {
    format!(r#"{{"type":"key","data":{{"down":{down},"key":{{"type":"qcode","data":"{key}"}}}}}}"#)
}

/// `desktop-input`: once the empty desktop is up, moves the mouse to the
/// editor's dock button, clicks it and types a few words. Then opens Settings from
/// the search field and picks another wallpaper there; the caller checks that it is on
/// the screen.
/// With `tablet` the pointer is placed by absolute position, as a USB tablet reports it.
fn drive_desktop(
    sock: &Path,
    png: &Path,
    golden: &Golden,
    tablet: bool,
    builtin: bool,
) -> Result<(), String> {
    let empty = Golden {
        path: golden.path.with_file_name("desktop-empty.png"),
        ..golden.clone()
    };
    let (width, height) =
        wait_screen(sock, png, &empty).map_err(|e| format!("before any input: {e}"))?;
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.set_viewport(width, height);
    let (x, y) = desktop.dock_button_center(zelqa_desktop::AppId::Editor);
    let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
    let send = |q: &mut crate::qmp::Qmp, events: String| -> Result<(), String> {
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{events}]}}"#)),
        )?;
        // Let the guest take each step before the next one.
        std::thread::sleep(Duration::from_millis(400));
        Ok(())
    };
    // The guest's pointer starts in the middle of the screen.
    let mut at = (width / 2, height / 2);
    let mut go = |q: &mut crate::qmp::Qmp, (x, y): (i32, i32)| -> Result<(), String> {
        let movement = if tablet {
            // Rounded up, so the guest's scaling lands on the same pixel.
            let scale = |v: i32, side: i32| (v * 0x7fff + side - 2) / (side - 1);
            format!(
                r#"{{"type":"abs","data":{{"axis":"x","value":{}}}}},{{"type":"abs","data":{{"axis":"y","value":{}}}}}"#,
                scale(x, width),
                scale(y, height)
            )
        } else {
            format!(
                r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                x - at.0,
                y - at.1
            )
        };
        send(q, movement)?;
        at = (x, y);
        std::thread::sleep(Duration::from_secs(1));
        Ok(())
    };
    let button = |q: &mut crate::qmp::Qmp, down: bool| {
        send(
            q,
            format!(r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#),
        )
    };
    // Long enough to wrap the driver's transfer ring (255 reports), and back to where
    // it started: a report lost or read twice leaves the pointer off the golden.
    for i in 0..600 {
        let step = if i % 2 == 0 { 1 } else { -1 };
        let (kind, value) = if tablet {
            ("abs", 0x4000 + step * 64)
        } else {
            ("rel", step)
        };
        q.execute(
            "input-send-event",
            Some(&format!(
                r#"{{"events":[{{"type":"{kind}","data":{{"axis":"x","value":{value}}}}}]}}"#
            )),
        )?;
        std::thread::sleep(Duration::from_millis(12));
    }
    go(&mut q, (x, y))?;
    button(&mut q, true)?;
    button(&mut q, false)?;
    desktop.handle_pointer(x, y);
    use zelqa_desktop::Key;
    let hold = |q: &mut crate::qmp::Qmp, key: &str, down: bool| send(q, key_event(key, down));
    // Down and up at once: the guest must not take a slow test for a held key.
    let tap = |q: &mut crate::qmp::Qmp, key: &str| {
        send(
            q,
            format!("{},{}", key_event(key, true), key_event(key, false)),
        )
    };
    // Mistakes first, and a held Backspace that takes them all away.
    for key in ["x", "y", "z", "x", "y", "z"] {
        tap(&mut q, key)?;
    }
    if builtin {
        // A real PS/2 keyboard repeats a held key itself; QEMU's does not, so here each
        // is rubbed out by a press of its own. The repeat bytes are tried on the host.
        for _ in 0..6 {
            tap(&mut q, "backspace")?;
        }
    } else {
        hold(&mut q, "backspace", true)?;
        std::thread::sleep(Duration::from_secs(3));
        hold(&mut q, "backspace", false)?;
    }
    // Then letters on their own, with Shift, with AltGr, and twice in a row.
    for (held, key, event) in [
        ("", "a", Key::Char('a')),
        ("", "semicolon", Key::Char('ø')),
        ("", "spc", Key::Space),
        ("shift", "apostrophe", Key::Char('Æ')),
        ("alt_r", "2", Key::Char('@')),
        ("", "l", Key::Char('l')),
        ("", "l", Key::Char('l')),
    ] {
        if !held.is_empty() {
            hold(&mut q, held, true)?;
        }
        tap(&mut q, key)?;
        if !held.is_empty() {
            hold(&mut q, held, false)?;
        }
        desktop.handle(event);
    }
    // QMP serves one client at a time, and a screen capture is a client too.
    drop(q);
    // Every pixel: a letter, or the caret, is less than what other pictures may differ by.
    let see = |scene: &str, what: &str| {
        let exact = Golden {
            path: golden.path.with_file_name(format!("{scene}.png")),
            max_diff_permille: 0,
            ..golden.clone()
        };
        wait_screen(sock, png, &exact).map_err(|e| format!("{what}: {e}"))
    };
    see("desktop-typed", "after typing")?;
    see("desktop-typed-off", "the caret does not go out")?;
    see("desktop-typed", "the caret does not come back")?;
    // A space has no ink: the caret is what shows that the key works.
    let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
    tap(&mut q, "spc")?;
    desktop.handle(Key::Space);
    drop(q);
    see("desktop-typed-space", "after one more space")?;
    // The window follows the pointer that holds its title, and stays when it is let go.
    let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
    let mut desktop = crate::scenes::editor_window(width, height)?;
    let (from, to) = crate::scenes::window_drag(&desktop).ok_or("the editor has no title")?;
    go(&mut q, from)?;
    button(&mut q, true)?;
    go(&mut q, to)?;
    button(&mut q, false)?;
    go(&mut q, (to.0, to.1 + 7))?;
    desktop.handle_pointer(from.0, from.1);
    desktop.drag(to.0, to.1);
    desktop.drop_window();
    drop(q);
    see("desktop-moved", "after moving the window")?;
    let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
    // The key with the logo opens the search field; its first answer is Settings.
    for (key, event) in [
        ("meta_l", Key::Find),
        ("i", Key::Char('i')),
        ("n", Key::Char('n')),
        ("n", Key::Char('n')),
        ("ret", Key::Enter),
    ] {
        tap(&mut q, key)?;
        desktop.handle(event);
    }
    drop(q);
    // The Settings app starts in a process of its own; then its page of wallpapers,
    // and one of them.
    see("desktop-settings-app", "after the settings app was opened")?;
    let steps = (1..=crate::scenes::SETTINGS_STEPS).map(|step| {
        let name = match step {
            1 => Some("desktop-settings-walls"),
            2 => Some("desktop-wallpaper"),
            3 => Some("desktop-wallpaper-again"),
            crate::scenes::SETTINGS_CHANGED => Some("desktop-settings-changed"),
            // The last is compared by the caller.
            _ => None,
        };
        (step, name)
    });
    for (step, name) in steps {
        let (_, at) = crate::scenes::settings_desktop(width, height, step)?;
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        go(&mut q, at)?;
        button(&mut q, true)?;
        button(&mut q, false)?;
        drop(q);
        if let Some(name) = name {
            see(name, "after a click in the settings app")?;
        }
    }
    Ok(())
}

/// `app-window`: opens the calculator from the dock, which starts its process, types a
/// sum on the keyboard, clicks a key of it with the mouse, closes it with its button and
/// opens it again. The screen is compared pixel for pixel at each step.
fn drive_app(sock: &Path, png: &Path, golden: &Golden, serial: &Path) -> Result<(), String> {
    use crate::scenes::{AppStep, calculator_desktop};
    let exact = |scene: &str| Golden {
        path: golden.path.with_file_name(format!("{scene}.png")),
        max_diff_permille: 0,
        bless: false,
        ..golden.clone()
    };
    let (width, height) = wait_screen(sock, png, &exact("desktop-empty"))
        .map_err(|e| format!("before any input: {e}"))?;
    let at = |step| calculator_desktop(width, height, step).map(|d| d.1);
    let dock = at(AppStep::Typed)?;
    let eight = at(AppStep::Clicked)?;
    let close = at(AppStep::Closed)?;
    let plus = at(AppStep::Overview)?;
    let card = at(AppStep::Chosen)?;
    let send = |events: String| -> Result<(), String> {
        // Connected anew each time: a screen capture is a client too.
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{events}]}}"#)),
        )?;
        std::thread::sleep(Duration::from_millis(400));
        Ok(())
    };
    let mut pointer = (width / 2, height / 2);
    let mut click = |to: (i32, i32)| -> Result<(), String> {
        send(format!(
            r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
            to.0 - pointer.0,
            to.1 - pointer.1
        ))?;
        pointer = to;
        for down in [true, false] {
            send(format!(
                r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#
            ))?;
        }
        Ok(())
    };
    let see = |scene: &str| {
        wait_screen(sock, png, &exact(scene))
            .map(|_| ())
            .map_err(|e| format!("{scene}: {e}"))
    };
    click(dock)?;
    // The process has to be there to hear the keys.
    std::thread::sleep(Duration::from_secs(5));
    // On a Norwegian keyboard the key right of 0 writes `+`.
    for key in ["7", "minus", "6", "ret"] {
        send(format!(
            "{},{}",
            key_event(key, true),
            key_event(key, false)
        ))?;
    }
    see("desktop-app")?;
    click(eight)?;
    see("desktop-app-clicked")?;
    click(close)?;
    see("desktop-app-closed")?;
    wait_exits(serial, 1)?;
    click(dock)?;
    see("desktop-app-reopened")?;
    // Forced to quit: the display hears of the end as it would of a crash.
    send(
        [
            key_event("ctrl", true),
            key_event("shift", true),
            key_event("esc", true),
            key_event("esc", false),
            key_event("shift", false),
            key_event("ctrl", false),
        ]
        .join(","),
    )?;
    see("desktop-app-ended")?;
    wait_exits(serial, 2)?;
    let log = std::fs::read(serial).map_err(|e| e.to_string())?;
    if !String::from_utf8_lossy(&log).contains("display: an app ended") {
        return Err("the display did not hear that the app ended".into());
    }
    click(dock)?;
    see("desktop-app-revived")?;
    // Two fingers on a trackpad come in as a wheel.
    send(r#"{"type":"btn","data":{"down":true,"button":"wheel-down"}}"#.into())?;
    send(r#"{"type":"btn","data":{"down":false,"button":"wheel-down"}}"#.into())?;
    let log = std::fs::read(serial).map_err(|e| e.to_string())?;
    if !String::from_utf8_lossy(&log).contains("display: wheel") {
        return Err("the wheel did not reach the display".into());
    }
    click(plus)?;
    send(
        [
            key_event("ctrl", true),
            key_event("alt", true),
            key_event("up", true),
            key_event("up", false),
            key_event("alt", false),
            key_event("ctrl", false),
        ]
        .join(","),
    )?;
    see("desktop-overview")?;
    click(card)?;
    see("desktop-overview-chosen")
}

/// `reader`: opens the calculator, starts the screen reader with its test key and waits
/// for it to have said what is on the screen: the window and every key in it.
/// `new-user`: the welcome is taken to its step for the user by Enter alone, the three
/// fields are filled in with the keyboard, and Enter there makes the user.
fn drive_new_user(sock: &Path, png: &Path, golden: &Golden, disk: &Path) -> Result<(), String> {
    wait_screen(sock, png, golden).map_err(|e| format!("at the first start: {e}"))?;
    let press = |key: &str| -> Result<(), String> {
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        let (down, up) = (key_event(key, true), key_event(key, false));
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{down},{up}]}}"#)),
        )?;
        std::thread::sleep(Duration::from_millis(900));
        Ok(())
    };
    // From the first step to the eighth.
    for _ in 1..8 {
        press("ret")?;
    }
    for text in ["ola", crate::storage::PASSWORD, crate::storage::PASSWORD] {
        press("tab")?;
        for key in text.chars().map(String::from) {
            press(&key)?;
        }
    }
    press("ret")?;
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        match crate::storage::kept_user(disk, crate::storage::PASSWORD) {
            Ok(()) => return Ok(()),
            Err(why) if Instant::now() >= deadline => return Err(why),
            Err(_) => std::thread::sleep(Duration::from_secs(1)),
        }
    }
}

/// The start after `new-user`: locked, and the password typed there lets in.
fn sign_in_again(sock: &Path, png: &Path, golden: &Golden) -> Result<(), String> {
    // The record is read and the screen locked before keys are taken.
    std::thread::sleep(Duration::from_secs(6));
    let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
    let keys = crate::storage::PASSWORD.chars().map(String::from);
    for key in keys.chain([String::from("ret")]) {
        let (down, up) = (key_event(&key, true), key_event(&key, false));
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{down},{up}]}}"#)),
        )?;
        std::thread::sleep(Duration::from_millis(400));
    }
    drop(q);
    wait_screen(sock, png, golden)
        .map(|_| ())
        .map_err(|e| format!("after the password: {e}"))
}

/// `login`: the machine starts locked. A wrong password keeps it so and says why; the
/// right one gives the desktop.
fn drive_login(sock: &Path, png: &Path, golden: &Golden) -> Result<(), String> {
    let scene = |name: &str| Golden {
        path: golden.path.with_file_name(format!("{name}.png")),
        ..golden.clone()
    };
    wait_screen(sock, png, golden).map_err(|e| format!("at the lock: {e}"))?;
    let write = |text: &str| -> Result<(), String> {
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        let keys = text.chars().map(String::from).chain([String::from("ret")]);
        for key in keys {
            let (down, up) = (key_event(&key, true), key_event(&key, false));
            q.execute(
                "input-send-event",
                Some(&format!(r#"{{"events":[{down},{up}]}}"#)),
            )?;
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(())
    };
    write("feil")?;
    wait_screen(sock, png, &scene("desktop-sign-in-wrong"))
        .map_err(|e| format!("after the wrong password: {e}"))?;
    write(crate::storage::PASSWORD)?;
    wait_screen(sock, png, &scene("desktop-empty"))
        .map(|_| ())
        .map_err(|e| format!("after the right password: {e}"))
}

fn drive_reader(sock: &Path, png: &Path, golden: &Golden, serial: &Path) -> Result<(), String> {
    open_from_dock(sock, png, golden, zelqa_desktop::AppId::Calculator)?;
    // The app has to be there to answer.
    std::thread::sleep(Duration::from_secs(5));
    let said = || -> Result<String, String> {
        let log = std::fs::read(serial).map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&log).into_owned())
    };
    if said()?.contains("reader: ") {
        return Err("the reader spoke before it was started".into());
    }
    {
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        let keys = [
            key_event("ctrl", true),
            key_event("alt", true),
            key_event("r", true),
            key_event("r", false),
            key_event("alt", false),
            key_event("ctrl", false),
        ]
        .join(",");
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{keys}]}}"#)),
        )?;
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    let log = loop {
        let log = said()?;
        if log.contains("reader: done") {
            break log;
        }
        if Instant::now() > deadline {
            return Err("the reader did not finish".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let lines: Vec<&str> = log
        .lines()
        .filter_map(|l| l.split_once("reader: ").map(|p| p.1.trim_end()))
        .collect();
    let window = lines
        .iter()
        .any(|l| l.starts_with("window ") && l.contains("app=calculator"));
    if !window {
        return Err("the reader was not told of the window".into());
    }
    let keys = [
        "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "+", "=", "C",
    ];
    for key in keys {
        let line = format!("element app=calculator role=knapp name=\"{key}\" state=\"\"");
        if !lines.contains(&line.as_str()) {
            return Err(format!("the reader was not told of {line}"));
        }
    }
    Ok(())
}

/// Waits until `n` processes of Varde apps have ended. The kernel says so when a
/// process is gone, not when somebody has asked for it.
fn wait_exits(serial: &Path, n: usize) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let log = std::fs::read(serial).map_err(|e| e.to_string())?;
        let ended = String::from_utf8_lossy(&log)
            .matches("(varde.elf) status 0")
            .count();
        if ended >= n {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("{ended} app processes have ended, not {n}"));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `app-files`: uses the file manager on the machine's file system: makes a folder and a
/// file, writes in it, finds it again in a new process, renames and removes. The screen is
/// compared pixel for pixel on the way.
fn drive_files(
    sock: &Path,
    png: &Path,
    golden: &Golden,
    serial: &Path,
    choose: bool,
) -> Result<(), String> {
    use crate::scenes::{Act, FILES_SCENES, files_desktop};
    let exact = |scene: &str| Golden {
        path: golden.path.with_file_name(format!("{scene}.png")),
        max_diff_permille: 0,
        bless: false,
        ..golden.clone()
    };
    if choose {
        // A new disk: the welcome comes by itself, and Escape is "Hopp over".
        let welcome = Golden {
            path: golden.path.with_file_name("desktop-first-start.png"),
            ..golden.clone()
        };
        wait_screen(sock, png, &welcome).map_err(|e| format!("at the first start: {e}"))?;
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        let (down, up) = (key_event("esc", true), key_event("esc", false));
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{down},{up}]}}"#)),
        )?;
    }
    let (width, height) = wait_screen(sock, png, &exact("desktop-empty"))
        .map_err(|e| format!("before any input: {e}"))?;
    let last = FILES_SCENES[FILES_SCENES.len() - 1];
    let acts = files_desktop(width, height, last)?.2;
    let send = |events: String| -> Result<(), String> {
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{events}]}}"#)),
        )?;
        std::thread::sleep(Duration::from_millis(400));
        Ok(())
    };
    let mut pointer = (width / 2, height / 2);
    let mut stops = 0;
    // The first click opens the app; its process has to be there to be clicked.
    let mut opening = true;
    for act in acts {
        match act {
            Act::Click(to) => {
                send(format!(
                    r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                    to.0 - pointer.0,
                    to.1 - pointer.1
                ))?;
                pointer = to;
                for down in [true, false] {
                    send(format!(
                        r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#
                    ))?;
                }
                if opening {
                    std::thread::sleep(Duration::from_secs(5));
                    opening = false;
                }
            }
            Act::Keys(keys) => {
                for key in keys {
                    send(format!(
                        "{},{}",
                        key_event(&key, true),
                        key_event(&key, false)
                    ))?;
                }
            }
            Act::WheelUp(notches) => {
                for _ in 0..notches {
                    send(r#"{"type":"btn","data":{"down":true,"button":"wheel-up"}}"#.into())?;
                    send(r#"{"type":"btn","data":{"down":false,"button":"wheel-up"}}"#.into())?;
                }
            }
            Act::Stopped => {
                stops += 1;
                wait_exits(serial, stops)?;
                opening = true;
            }
            Act::See(name) => {
                wait_screen(sock, png, &exact(name)).map_err(|e| format!("{name}: {e}"))?;
            }
        }
    }
    if choose {
        // A choice in the control center, to be kept: notifications off.
        let mut desktop = zelqa_desktop::Desktop::new();
        desktop.set_viewport(width, height);
        desktop.toggle_control();
        let notices = desktop.control_item_center(1).ok_or("no control center")?;
        for to in [desktop.control_button_center(), notices] {
            send(format!(
                r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                to.0 - pointer.0,
                to.1 - pointer.1
            ))?;
            pointer = to;
            for down in [true, false] {
                send(format!(
                    r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#
                ))?;
            }
        }
    }
    Ok(())
}

/// Waits for the empty desktop and clicks `app` in the dock.
fn open_from_dock(
    sock: &Path,
    png: &Path,
    golden: &Golden,
    app: zelqa_desktop::AppId,
) -> Result<(), String> {
    let empty = Golden {
        path: golden.path.with_file_name("desktop-empty.png"),
        ..golden.clone()
    };
    let (width, height) =
        wait_screen(sock, png, &empty).map_err(|e| format!("before any input: {e}"))?;
    let (x, y) = crate::scenes::dock_button(app, width, height);
    {
        // Dropped before the capture: QMP serves one client at a time.
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        let mut send = |events: String| -> Result<(), String> {
            q.execute(
                "input-send-event",
                Some(&format!(r#"{{"events":[{events}]}}"#)),
            )?;
            std::thread::sleep(Duration::from_millis(400));
            Ok(())
        };
        // The guest's pointer starts in the middle of the screen.
        send(format!(
            r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
            x - width / 2,
            y - height / 2
        ))?;
        for down in [true, false] {
            send(format!(
                r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#
            ))?;
        }
    }
    Ok(())
}

/// Opens `app` from the dock, which starts its process, types `keys` in it, and compares
/// the screen pixel for pixel.
fn drive_dock_app(
    sock: &Path,
    png: &Path,
    golden: &Golden,
    app: zelqa_desktop::AppId,
    keys: &str,
) -> Result<(), String> {
    open_from_dock(sock, png, golden, app)?;
    type_keys(sock, keys)?;
    let exact = Golden {
        max_diff_permille: 0,
        bless: false,
        ..golden.clone()
    };
    wait_screen(sock, png, &exact).map(|_| ())
}

/// Opens the sound page of Settings from the dock and presses the key that plays the
/// notice, on a screen of 1280 by 800, and waits until it has been played.
fn hear_from_settings(sock: &Path, serial: &Path) -> Result<(), String> {
    const SIZE: (i32, i32) = (1280, 800);
    // The sound page in the side bar, and the key beside "Varsel".
    const PAGE: (i32, i32) = (370, 347);
    const KEY: (i32, i32) = (957, 424);
    let dock = crate::scenes::dock_button(zelqa_desktop::AppId::Settings, SIZE.0, SIZE.1);
    {
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        let mut send = |events: String| -> Result<(), String> {
            q.execute(
                "input-send-event",
                Some(&format!(r#"{{"events":[{events}]}}"#)),
            )?;
            std::thread::sleep(Duration::from_millis(400));
            Ok(())
        };
        // The pointer starts in the middle and is moved from place to place.
        let mut at = (SIZE.0 / 2, SIZE.1 / 2);
        for (to, wait) in [(dock, 6), (PAGE, 3), (KEY, 0)] {
            send(format!(
                r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                to.0 - at.0,
                to.1 - at.1
            ))?;
            at = to;
            for down in [true, false] {
                send(format!(
                    r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#
                ))?;
            }
            // The app has to start, and then to draw its page.
            std::thread::sleep(Duration::from_secs(wait));
        }
    }
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let log = std::fs::read(serial).map_err(|e| e.to_string())?;
        if String::from_utf8_lossy(&log)
            .matches("audio: chime played")
            .count()
            >= 2
        {
            return Ok(());
        }
        if Instant::now() > until {
            return Err("the key on the sound page played nothing".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The whole welcome on the running system: opened from the dock through the page about
/// ZELQA, seen, gone through with Enter, and seen again on its last step.
fn drive_welcome(sock: &Path, png: &Path, golden: &Golden) -> Result<(), String> {
    let empty = Golden {
        path: golden.path.with_file_name("desktop-empty.png"),
        ..golden.clone()
    };
    let (width, height) =
        wait_screen(sock, png, &empty).map_err(|e| format!("before any input: {e}"))?;
    let (_, clicks) = crate::scenes::welcome_desktop(width, height, 0)?;
    // The guest's pointer starts in the middle of the screen.
    let mut at = (width / 2, height / 2);
    for (i, &to) in clicks.iter().enumerate() {
        send_events(
            sock,
            &[
                format!(
                    r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                    to.0 - at.0,
                    to.1 - at.1
                ),
                r#"{"type":"btn","data":{"down":true,"button":"left"}}"#.to_string(),
                r#"{"type":"btn","data":{"down":false,"button":"left"}}"#.to_string(),
            ],
        )?;
        at = to;
        // The app has to start, and then to draw its page.
        std::thread::sleep(Duration::from_secs(if i == 0 { 6 } else { 2 }));
    }
    let exact = |name: &str| Golden {
        path: golden.path.with_file_name(name),
        max_diff_permille: 0,
        bless: false,
        ..golden.clone()
    };
    wait_screen(sock, png, &exact("desktop-welcome.png")).map_err(|e| format!("greeting: {e}"))?;
    let enter = format!("{},{}", key_event("ret", true), key_event("ret", false));
    send_events(sock, &vec![enter; 9])?;
    wait_screen(sock, png, &exact("desktop-welcome-done.png"))
        .map(|_| ())
        .map_err(|e| format!("last step: {e}"))
}

/// Opens the page about Wi-Fi, joins the network on it that can be joined, and looks at
/// the page before and after.
fn drive_wifi(sock: &Path, png: &Path, golden: &Golden) -> Result<(), String> {
    let scene = |name: &str| Golden {
        path: golden.path.with_file_name(name),
        max_diff_permille: 0,
        bless: false,
        ..golden.clone()
    };
    let (width, height) = wait_screen(sock, png, &scene("desktop-empty.png"))
        .map_err(|e| format!("before any input: {e}"))?;
    let (_, clicks) = crate::scenes::wifi_desktop(width, height, true)?;
    let mut at = (width / 2, height / 2);
    for (i, &to) in clicks.iter().enumerate() {
        let (x, y) = (to.0 - at.0, to.1 - at.1);
        send_events(
            sock,
            &[
                format!(
                    r#"{{"type":"rel","data":{{"axis":"x","value":{x}}}}},{{"type":"rel","data":{{"axis":"y","value":{y}}}}}"#
                ),
                r#"{"type":"btn","data":{"down":true,"button":"left"}}"#.to_string(),
                r#"{"type":"btn","data":{"down":false,"button":"left"}}"#.to_string(),
            ],
        )?;
        at = to;
        std::thread::sleep(Duration::from_secs(if i == 0 { 6 } else { 2 }));
        if i == 1 {
            wait_screen(sock, png, &scene("desktop-wifi-list.png"))
                .map_err(|e| format!("the list: {e}"))?;
        }
    }
    let keys: Vec<String> = crate::scenes::WIFI_PASSWORD
        .chars()
        .map(String::from)
        .chain([String::from("ret")])
        .map(|key| format!("{},{}", key_event(&key, true), key_event(&key, false)))
        .collect();
    send_events(sock, &keys)?;
    wait_screen(sock, png, &scene("desktop-wifi-joined.png"))
        .map(|_| ())
        .map_err(|e| format!("joined: {e}"))
}

/// Types `keys` into the app that has been opened, one at a time.
fn type_keys(sock: &Path, keys: &str) -> Result<(), String> {
    {
        // Dropped before the capture: QMP serves one client at a time.
        let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
        let mut send = |events: String| -> Result<(), String> {
            q.execute(
                "input-send-event",
                Some(&format!(r#"{{"events":[{events}]}}"#)),
            )?;
            std::thread::sleep(Duration::from_millis(400));
            Ok(())
        };
        if !keys.is_empty() {
            // The process has to be there to hear them.
            std::thread::sleep(Duration::from_secs(5));
        }
        for c in keys.chars() {
            let code = match c {
                '\n' => "ret".to_string(),
                '\u{1b}' => "esc".to_string(),
                ' ' => "spc".to_string(),
                '^' => "pgup".to_string(),
                '§' => "ctrl+t".to_string(),
                '×' => "ctrl+w".to_string(),
                '\t' => "tab".to_string(),
                '.' => "dot".to_string(),
                // As on the Norwegian keyboard.
                ':' => "shift+dot".to_string(),
                '/' => "shift+7".to_string(),
                c => c.to_string(),
            };
            let (held, code) = match code.split_once('+') {
                Some((held, code)) => (Some(held), code),
                None => (None, code.as_str()),
            };
            let mut events = vec![key_event(code, true), key_event(code, false)];
            if let Some(held) = held {
                events.insert(0, key_event(held, true));
                events.push(key_event(held, false));
            }
            send(events.join(","))?;
        }
    }
    Ok(())
}

/// `app-nett`: the start page, then a page fetched with the keyboard, a list of choices
/// opened on it, then the start page again, where what was visited has been read back from the guest's files.
fn drive_nett(
    sock: &Path,
    png: &Path,
    golden: &Golden,
    app: zelqa_desktop::AppId,
    keys: &str,
) -> Result<(), String> {
    let exact = |name: &str| Golden {
        path: golden.path.with_file_name(name),
        max_diff_permille: 0,
        bless: false,
        ..golden.clone()
    };
    open_from_dock(sock, png, golden, app)?;
    let (width, height) = wait_screen(sock, png, &exact("desktop-nett-start.png"))
        .map_err(|e| format!("on the start page: {e}"))?;
    type_keys(sock, keys)?;
    wait_screen(sock, png, &exact("desktop-nett.png")).map_err(|e| format!("the page: {e}"))?;
    type_keys(sock, crate::scenes::NETT_LIST)?;
    wait_screen(sock, png, &exact("desktop-nett-list.png"))
        .map_err(|e| format!("the open list: {e}"))?;
    // A new tab beside the page, and back to the page when it is closed.
    type_keys(sock, "\u{1b}§")?;
    wait_screen(sock, png, &exact("desktop-nett-tabs.png")).map_err(|e| format!("tabs: {e}"))?;
    type_keys(sock, "×")?;
    let (x, y) = crate::scenes::dock_button(app, width, height);
    let (to_x, to_y) = crate::scenes::nett_home_button(width, height)?;
    send_events(
        sock,
        &[
            format!(
                r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                to_x - x,
                to_y - y
            ),
            r#"{"type":"btn","data":{"down":true,"button":"left"}}"#.to_string(),
            r#"{"type":"btn","data":{"down":false,"button":"left"}}"#.to_string(),
        ],
    )?;
    wait_screen(sock, png, &exact("desktop-nett-home.png"))
        .map(|_| ())
        .map_err(|e| format!("back on the start page: {e}"))
}

/// Opens the calculator and then the system app from the dock, ends the calculator from
/// the system app with the keyboard, and checks each time what the guest says it sees.
fn watch_system_app(sock: &Path, png: &Path, golden: &Golden, serial: &Path) -> Result<(), String> {
    open_from_dock(sock, png, golden, zelqa_desktop::AppId::Calculator)?;
    std::thread::sleep(Duration::from_secs(5));
    let (x, y) = crate::scenes::dock_button(zelqa_desktop::AppId::Calculator, 1280, 800);
    let (to_x, to_y) = crate::scenes::dock_button(zelqa_desktop::AppId::Monitor, 1280, 800);
    send_events(
        sock,
        &[
            format!(
                r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
                to_x - x,
                to_y - y
            ),
            r#"{"type":"btn","data":{"down":true,"button":"left"}}"#.to_string(),
            r#"{"type":"btn","data":{"down":false,"button":"left"}}"#.to_string(),
        ],
    )?;
    let with = wait_tasks(serial, 0, |n| n >= 3)?;
    // Time for the list, and for the graph to have something to show.
    std::thread::sleep(Duration::from_secs(10));
    capture_screen(sock, png)?;
    // Past the three ways of sorting to the one button there is: Enter asks, and Enter
    // once more means it.
    let key = |code: &str| format!("{},{}", key_event(code, true), key_event(code, false));
    let press = [key("tab"), key("tab"), key("tab"), key("tab"), key("ret")];
    send_events(sock, &press)?;
    std::thread::sleep(Duration::from_secs(1));
    send_events(sock, &[key("ret")])?;
    wait_tasks(serial, with.1, |n| n == with.0 - 1)
        .map(|_| ())
        .map_err(|e| format!("after ending the calculator: {e}"))
}

/// Sends each group of input events, with time for the guest to take them in.
fn send_events(sock: &Path, events: &[String]) -> Result<(), String> {
    let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
    for group in events {
        q.execute(
            "input-send-event",
            Some(&format!(r#"{{"events":[{group}]}}"#)),
        )?;
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

/// Waits until the system app says, after byte `from` of the serial log, a number of
/// tasks that is `wanted`; gives the number and where it was said.
fn wait_tasks(
    serial: &Path,
    from: usize,
    wanted: impl Fn(u32) -> bool,
) -> Result<(u32, usize), String> {
    const SAYS: &str = "app: the system app sees ";
    let start = Instant::now();
    loop {
        let said = std::fs::read(serial).map_err(|e| format!("read the serial log: {e}"))?;
        let said = String::from_utf8_lossy(&said);
        let mut at = from.min(said.len());
        while let Some(found) = said.get(at..).and_then(|rest| rest.find(SAYS)) {
            at += found + SAYS.len();
            let number = said[at..].split_whitespace().next();
            if let Some(n) = number.and_then(|n| n.parse().ok())
                && wanted(n)
            {
                return Ok((n, at));
            }
        }
        if start.elapsed() > Duration::from_secs(40) {
            return Err("the system app never saw what was waited for".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Boots `launch`, waits for `ZELQA-TEST: PASS|FAIL <name>` within `timeout`, and returns.
///
/// With `screen_out` set, the screen is captured over QMP right after the guest reports PASS,
/// checked to be a real, non-blank picture, and saved as PNG; failing that fails the test.
pub fn run_test(
    launch: &Launch,
    name: &str,
    expect_line: Option<&str>,
    timeout: Duration,
    serial_log: &Path,
    screen_out: Option<&Path>,
    golden: Option<&Golden>,
) -> Result<Outcome, String> {
    let tag = format!("{} [{}, {}]", name, launch.arch.name(), launch.accel.name());
    let mut capture = |passed: bool| -> Result<(), String> {
        if let (true, "endurance", Some(sock)) = (passed, name, &launch.qmp) {
            return crate::endurance::run(sock, serial_log);
        }
        // A recording of the sound gets its lengths only when QEMU ends by itself.
        if let (true, "desktop-sound", Some(sock)) = (passed, name, &launch.qmp) {
            // The places are those of the x86 machine's screen.
            if launch.arch == Arch::X86_64 {
                hear_from_settings(sock, serial_log)?;
            }
            let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
            q.execute("quit", None)?;
            drop(q);
            std::thread::sleep(Duration::from_secs(1));
            return Ok(());
        }
        match (passed, screen_out, &launch.qmp) {
            (true, Some(png), Some(sock)) => {
                if ["desktop-input", "desktop-tablet", "desktop-ps2"].contains(&name) {
                    let golden = golden.ok_or("desktop-input needs a golden")?;
                    let builtin = name == "desktop-ps2";
                    drive_desktop(sock, png, golden, name == "desktop-tablet", builtin)?;
                    // Blessing comes from the host render, never from here.
                    return wait_screen(sock, png, golden).map(|_| ());
                }
                if name == "app-window" {
                    let golden = golden.ok_or("app-window needs a golden")?;
                    return drive_app(sock, png, golden, serial_log);
                }
                if name == "app-welcome" {
                    let golden = golden.ok_or("app-welcome needs a golden")?;
                    return drive_welcome(sock, png, golden);
                }
                if name == "app-images" {
                    let golden = golden.ok_or("app-images needs a golden")?;
                    return drive_dock_app(sock, png, golden, zelqa_desktop::AppId::Images, "");
                }
                if name == "app-terminal" {
                    let golden = golden.ok_or("app-terminal needs a golden")?;
                    let line = crate::scenes::TERMINAL_LINE;
                    let app = zelqa_desktop::AppId::Terminal;
                    return drive_dock_app(sock, png, golden, app, line);
                }
                if name == "app-system" {
                    // What it shows changes all the time, so the guest says what it
                    // was given instead of the picture being compared.
                    let golden = golden.ok_or("app-system needs a golden")?;
                    return watch_system_app(sock, png, golden, serial_log);
                }
                if name == "app-nett" {
                    let golden = golden.ok_or("app-nett needs a golden")?;
                    let line = crate::scenes::NETT_LINE;
                    let app = zelqa_desktop::AppId::Browser;
                    return drive_nett(sock, png, golden, app, line);
                }
                if name == "app-files" || name == "storage" {
                    // The second boot of `storage` asks for no picture and gets no input.
                    let golden = golden.ok_or("app-files needs a golden")?;
                    drive_files(sock, png, golden, serial_log, name == "storage")?;
                    if name == "storage" {
                        // Time for the last change to be saved.
                        std::thread::sleep(Duration::from_secs(8));
                    }
                    return Ok(());
                }
                if name == "clock" {
                    // It must first show the minute the machine was started in.
                    let golden = golden.ok_or("clock needs a golden")?;
                    let before = Golden {
                        path: golden.path.with_file_name("desktop-clock-before.png"),
                        ..golden.clone()
                    };
                    wait_screen(sock, png, &before).map_err(|e| format!("at 00:12: {e}"))?;
                    return wait_screen(sock, png, golden)
                        .map(|_| ())
                        .map_err(|e| format!("at 00:13: {e}"));
                }
                if name == "new-user" {
                    let golden = golden.ok_or("new-user needs a golden")?;
                    let disk = serial_log.with_file_name("data.img");
                    return drive_new_user(sock, png, golden, &disk);
                }
                if name == "new-user-again" {
                    let golden = golden.ok_or("new-user needs a golden")?;
                    return sign_in_again(sock, png, golden);
                }
                if name == "login" {
                    let golden = golden.ok_or("login needs a golden")?;
                    return drive_login(sock, png, golden);
                }
                if name == "wifi-page" {
                    let golden = golden.ok_or("wifi-page needs a golden")?;
                    return drive_wifi(sock, png, golden);
                }
                if name == "reader" {
                    let golden = golden.ok_or("reader needs a golden")?;
                    return drive_reader(sock, png, golden, serial_log);
                }
                if name == "display-restart" {
                    // The keyboard must reach the display service that took over.
                    let golden = golden.ok_or("display-restart needs a golden")?;
                    wait_screen(sock, png, golden)?;
                    let mut q = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
                    for key in ["meta_l", "b"] {
                        q.execute(
                            "input-send-event",
                            Some(&format!(
                                r#"{{"events":[{},{}]}}"#,
                                key_event(key, true),
                                key_event(key, false)
                            )),
                        )?;
                        std::thread::sleep(Duration::from_millis(500));
                    }
                    drop(q);
                    let found = Golden {
                        path: golden.path.with_file_name("desktop-search.png"),
                        ..golden.clone()
                    };
                    return wait_screen(sock, png, &found)
                        .map(|_| ())
                        .map_err(|e| format!("after typing: {e}"));
                }
                let img = capture_screen(sock, png)?;
                golden.map_or(Ok(()), |g| g.check(&img))
            }
            (true, Some(_), None) => Err("screen capture requested but QMP is disabled".into()),
            _ => Ok(()),
        }
    };
    // On a timeout, record where each vCPU is, so a hang can be diagnosed from the log alone
    // (this is how the aarch64 TCG lost-wake-up hang was found, D16).
    let mut on_timeout = || launch.qmp.as_deref().and_then(vcpu_state);
    let input_qmp = if name == "driver-input" || name == "xhci-hid" {
        launch.qmp.clone()
    } else {
        None
    };
    let tty_input = name == "unix" || name == "recovery-test" || name == "recovery-flag-test";
    let mut outcome = run_command(
        launch.command()?,
        name,
        expect_line,
        input_qmp,
        tty_input,
        &tag,
        timeout,
        serial_log,
        &mut capture,
        &mut on_timeout,
    )?;
    outcome.accel = Some(launch.accel);
    Ok(outcome)
}

/// How often a screen-only test captures the screen.
const SCREEN_POLL: Duration = Duration::from_millis(250);

/// Boots `launch`, which has no serial console, and captures the screen over QMP until it
/// equals `golden` exactly (PASS), QEMU exits, or `timeout` passes (FAIL).
///
/// For tests where the guest has no serial line to report on (D22): the screen is its only
/// output, so the screen is the verdict. The golden must come from the host render (`check`),
/// never from blessing a capture, so `golden.bless` is refused.
pub fn run_screen_test(
    launch: &Launch,
    name: &str,
    timeout: Duration,
    screen_out: &Path,
    golden: &Golden,
) -> Result<Outcome, String> {
    if golden.bless {
        return Err(format!(
            "{name}: screen-only tests compare with the host render; bless that with `ZELQA_BLESS=1 just check`"
        ));
    }
    let sock = launch
        .qmp
        .as_deref()
        .ok_or("a screen-only test needs QMP")?;
    let tag = format!("{} [{}, {}]", name, launch.arch.name(), launch.accel.name());
    let mut c = launch.command()?;
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let start = Instant::now();
    let mut child = c
        .spawn()
        .map_err(|e| format!("failed to start {}: {e}", c.get_program().to_string_lossy()))?;
    let pid = child.id();
    let mut stderr = child.stderr.take().ok_or("no QEMU stderr")?;
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let mut last = String::from("no screen captured yet");
    let mut captures = 0usize;
    let verdict: Result<(), String> = loop {
        if start.elapsed() >= timeout {
            let mut why = format!(
                "timeout after {:.1}s; last screen: {last}",
                timeout.as_secs_f64()
            );
            if let Some(state) = vcpu_state(sock) {
                why.push_str(&format!("\n  vcpu state at timeout: {state}"));
            }
            break Err(why);
        }
        if let Ok(Some(status)) = child.try_wait() {
            break Err(format!(
                "QEMU exited ({status}) before the screen matched; last screen: {last}"
            ));
        }
        std::thread::sleep(SCREEN_POLL);
        match capture_screen(sock, screen_out).and_then(|img| golden.check(&img)) {
            Ok(()) => break Ok(()),
            Err(e) => {
                captures += 1;
                last = e;
            }
        }
    };
    let elapsed = start.elapsed();
    let exited = matches!(child.try_wait(), Ok(Some(_)));
    reap(&mut child);
    let stderr_text = err_reader.join().unwrap_or_default();
    let (passed, summary) = match verdict {
        Ok(()) => (
            true,
            format!(
                "PASS {tag} in {:.2}s (screen matched after {captures} earlier captures{})",
                elapsed.as_secs_f64(),
                if exited {
                    String::new()
                } else {
                    format!("; QEMU pid {pid} killed after result")
                }
            ),
        ),
        Err(why) => {
            let mut s = format!("FAIL {tag}: {why}");
            if !stderr_text.trim().is_empty() {
                s.push_str(&format!("\n  qemu stderr: {}", stderr_text.trim()));
            }
            (false, s)
        }
    };
    Ok(Outcome {
        passed,
        summary,
        elapsed,
        log: Vec::new(),
        pid,
        accel: Some(launch.accel),
    })
}

/// The program counter and processor state lines of every vCPU, via `info registers -a`.
fn vcpu_state(sock: &Path) -> Option<String> {
    let mut qmp = crate::qmp::Qmp::connect(sock, Duration::from_secs(5)).ok()?;
    let text = qmp.hmp("info registers -a").ok()?;
    Some(summarise_registers(&text))
}

/// Keeps only the lines that say where a CPU is and in which state.
pub fn summarise_registers(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| {
            l.starts_with("CPU#")
                || l.starts_with("PC=")
                || l.starts_with("RIP=")
                || l.starts_with("PSTATE=")
                || l.starts_with("RAX=")
        })
        .map(|l| l.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Takes a QMP screendump, verifies it is a plausible non-blank screen, and writes a PNG.
fn capture_screen(sock: &Path, png: &Path) -> Result<crate::ppm::Image, String> {
    let ppm_path = png.with_extension("ppm");
    let _ = std::fs::remove_file(&ppm_path);
    let mut qmp = crate::qmp::Qmp::connect(sock, Duration::from_secs(10))?;
    qmp.screendump(&ppm_path)?;
    let data = std::fs::read(&ppm_path).map_err(|e| format!("read screendump: {e}"))?;
    let img = crate::ppm::Image::parse_ppm(&data)?;
    if img.width < 320 || img.height < 200 {
        return Err(format!("screen is only {}x{}", img.width, img.height));
    }
    screen_content_check(&img)?;
    std::fs::write(png, crate::png::encode(&img)).map_err(|e| e.to_string())?;
    Ok(img)
}

/// Minimum number of distinct colours a captured screen must contain.
pub const MIN_SCREEN_COLOURS: usize = 16;
/// Maximum share (percent) of the screen one colour may cover.
pub const MAX_DOMINANT_PERCENT: usize = 80;

/// Rejects screens that are blank or nearly blank. A firmware boot screen (black with a little
/// text and a logo) fails this on purpose: only a screen mostly drawn by ZELQA passes.
pub fn screen_content_check(img: &crate::ppm::Image) -> Result<(), String> {
    if img.width < 320 || img.height < 200 {
        return Err(format!("screen is only {}x{}", img.width, img.height));
    }
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for p in img.rgb.as_chunks::<3>().0 {
        *counts.entry(*p).or_default() += 1;
    }
    let total = img.width * img.height;
    let dominant = counts.values().copied().max().unwrap_or(0);
    if dominant * 100 > total * MAX_DOMINANT_PERCENT {
        return Err(format!(
            "screen looks blank: one colour covers {}% (max {MAX_DOMINANT_PERCENT}%)",
            dominant * 100 / total
        ));
    }
    if counts.len() < MIN_SCREEN_COLOURS {
        return Err(format!(
            "screen has only {} colours (min {MIN_SCREEN_COLOURS})",
            counts.len()
        ));
    }
    Ok(())
}

/// A golden reference image and how strictly a capture must match it.
#[derive(Debug, Clone)]
pub struct Golden {
    pub path: PathBuf,
    /// Allowed per-channel difference before a pixel counts as different.
    pub channel_tolerance: u8,
    /// Allowed share of differing pixels, in parts per thousand.
    pub max_diff_permille: usize,
    /// Write the capture as the new golden instead of comparing (`ZELQA_BLESS=1`, never in `ci`).
    pub bless: bool,
    /// Glyph rectangles ignored in the compare (D40). Empty for screens that must match bit-for-bit.
    pub masks: Vec<crate::ppm::Mask>,
}

impl Golden {
    /// Compares `img` to the golden PNG. With `bless` set the golden is (re)written instead.
    pub fn check(&self, img: &crate::ppm::Image) -> Result<(), String> {
        if self.bless {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&self.path, crate::png::encode(img)).map_err(|e| e.to_string())?;
            eprintln!("blessed golden image {}", self.path.display());
            return Ok(());
        }
        let data = std::fs::read(&self.path).map_err(|e| {
            format!(
                "golden {} unreadable ({e}); run with ZELQA_BLESS=1",
                self.path.display()
            )
        })?;
        let golden = crate::png::decode(&data)?;
        let d = crate::ppm::compare_masked(img, &golden, self.channel_tolerance, &self.masks)?;
        if d.differing_pixels * 1000 > d.total_pixels * self.max_diff_permille {
            return Err(format!(
                "screen differs from golden {}: {} of {} pixels",
                self.path.display(),
                d.differing_pixels,
                d.total_pixels
            ));
        }
        Ok(())
    }
}

/// Runs any command whose stdout is a guest serial console and judges it like a QEMU test.
///
/// With `expect_line`, an exact serial line (after trimming) also counts as PASS: used for
/// tests whose correct outcome is a specific message from code that cannot know it is being
/// tested (e.g. the loader refusing a broken kernel).
#[allow(clippy::too_many_arguments)]
pub fn run_command(
    mut c: Command,
    name: &str,
    expect_line: Option<&str>,
    input_qmp: Option<PathBuf>,
    tty_input: bool,
    tag: &str,
    timeout: Duration,
    serial_log: &Path,
    on_result: &mut dyn FnMut(bool) -> Result<(), String>,
    on_timeout: &mut dyn FnMut() -> Option<String>,
) -> Result<Outcome, String> {
    c.stdin(if tty_input {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let start = Instant::now();
    let mut child = c
        .spawn()
        .map_err(|e| format!("failed to start {}: {e}", c.get_program().to_string_lossy()))?;
    let pid = child.id();
    let mut stdin = child.stdin.take();
    let mut stdout = child.stdout.take().ok_or("no QEMU stdout")?;
    let mut stderr = child.stderr.take().ok_or("no QEMU stderr")?;
    let mut raw_log = std::fs::File::create(serial_log).map_err(|e| e.to_string())?;
    let watch_tty = tty_input;
    let recovery_tty = name == "recovery-test";
    let recovery_flag_tty = name == "recovery-flag-test";

    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut dec = LineDecoder::default();
        let mut buf = [0u8; 4096];
        let mut injected = false;
        let mut tty_stage = 0u8;
        let mut recovery_stage = 0u8;
        let mut recovery_flag_stage = 0u8;
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let _ = raw_log.write_all(&buf[..n]);
                    for line in dec.feed(&buf[..n]) {
                        if let Some(qmp) = input_qmp.as_deref()
                            && !injected
                            && (line.contains("driver-input-ready")
                                || line.contains("xhci-hid-ready"))
                        {
                            injected = true;
                            inject_input(qmp);
                        }
                        if watch_tty && tty_stage == 0 && line.contains("unix-tty-ready") {
                            tty_stage = 1;
                            if tx.send(Event::InputReady(b"echo tty-ok\n")).is_err() {
                                return;
                            }
                        } else if watch_tty && tty_stage == 1 && line.trim() == "tty-ok" {
                            tty_stage = 2;
                            if tx.send(Event::InputReady(b"tr ? -\n")).is_err() {
                                return;
                            }
                        } else if watch_tty && tty_stage == 2 && line.trim() == "tr ? -" {
                            tty_stage = 3;
                            if tx.send(Event::InputReady(b"tty-child?ok\n\x04")).is_err() {
                                return;
                            }
                        } else if watch_tty && tty_stage == 3 && line.trim() == "tty-child-ok" {
                            tty_stage = 4;
                            if tx.send(Event::InputReady(b"exit\n")).is_err() {
                                return;
                            }
                        }
                        if recovery_tty && recovery_stage == 0 && line.contains("recovery: ready") {
                            recovery_stage = 1;
                            if tx.send(Event::InputReady(b"b\n")).is_err() {
                                return;
                            }
                        } else if recovery_tty
                            && recovery_stage == 1
                            && line.trim() == "recovery: selected slot B"
                        {
                            recovery_stage = 2;
                            if tx.send(Event::InputReady(b"reinstall\n")).is_err() {
                                return;
                            }
                        }
                        if recovery_flag_tty
                            && recovery_flag_stage == 0
                            && line.contains("recovery: ready")
                        {
                            recovery_flag_stage = 1;
                            if tx.send(Event::InputReady(b"list\n")).is_err() {
                                return;
                            }
                        } else if recovery_flag_tty
                            && recovery_flag_stage == 1
                            && line.trim() == "recovery: list"
                        {
                            recovery_flag_stage = 2;
                            if tx.send(Event::InputReady(b"a\n")).is_err() {
                                return;
                            }
                        } else if recovery_flag_tty
                            && recovery_flag_stage == 2
                            && line.trim() == "recovery: selected slot A"
                        {
                            recovery_flag_stage = 3;
                            if tx.send(Event::InputReady(b"boot\n")).is_err() {
                                return;
                            }
                        }
                        if tx.send(Event::Line(line)).is_err() {
                            return;
                        }
                    }
                }
            }
        }
        if let Some(rest) = dec.flush() {
            let _ = tx.send(Event::Line(rest));
        }
        let _ = tx.send(Event::Closed);
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    let deadline = start + timeout;
    let mut log = Vec::new();
    let verdict: Result<(), String> = loop {
        let now = Instant::now();
        if now >= deadline {
            break Err(format!(
                "timeout after {:.1}s without a result marker",
                timeout.as_secs_f64()
            ));
        }
        match rx.recv_timeout(deadline - now) {
            Ok(Event::InputReady(input)) => {
                if let Some(si) = stdin.as_mut() {
                    let _ = si.write_all(input);
                    let _ = si.flush();
                }
            }
            Ok(Event::Line(line)) => {
                let marker = parse_marker(&line);
                let expected = expect_line.is_some_and(|e| line.trim() == e);
                log.push(line);
                if expected {
                    break Ok(());
                }
                match marker {
                    Some(Marker::Pass(n)) if n == name => break Ok(()),
                    Some(Marker::Pass(n)) => {
                        break Err(format!("guest reported PASS for '{n}', expected '{name}'"));
                    }
                    Some(Marker::Fail { name: n, detail }) => {
                        break Err(format!("guest reported FAIL {n} {detail}"));
                    }
                    None => {}
                }
            }
            Ok(Event::Closed) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err("QEMU exited without a result marker".into());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    let elapsed = start.elapsed();
    let verdict = match verdict {
        Ok(()) => on_result(true).map_err(|e| format!("post-PASS check failed: {e}")),
        Err(e) => {
            let _ = on_result(false);
            Err(e)
        }
    };

    // Let the guest power off on its own for a moment, then make sure QEMU is gone.
    let timed_out = verdict.as_ref().is_err_and(|e| e.starts_with("timeout"));
    let verdict = match verdict {
        Err(e) if timed_out => Err(match on_timeout() {
            Some(state) => format!("{e}\n  vcpu state at timeout: {state}"),
            None => e,
        }),
        v => v,
    };
    let grace = Instant::now()
        + if timed_out {
            Duration::ZERO
        } else {
            Duration::from_secs(5)
        };
    while Instant::now() < grace {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let exited_cleanly = matches!(child.try_wait(), Ok(Some(_)));
    reap(&mut child);
    let _ = reader.join();
    let stderr_text = err_reader.join().unwrap_or_default();
    for line in rx.try_iter() {
        if let Event::Line(l) = line {
            log.push(l);
        }
    }

    let killed_note = format!(" (QEMU pid {pid} killed after result)");
    let outcome = match verdict {
        Ok(()) => Outcome {
            passed: true,
            summary: format!(
                "PASS {tag} in {:.2}s{}",
                elapsed.as_secs_f64(),
                if exited_cleanly { "" } else { &killed_note }
            ),
            elapsed,
            log,
            pid,
            accel: None,
        },
        Err(why) => {
            let mut summary = format!("FAIL {tag}: {why}");
            if !stderr_text.trim().is_empty() {
                summary.push_str(&format!("\n  qemu stderr: {}", stderr_text.trim()));
            }
            Outcome {
                passed: false,
                summary,
                elapsed,
                log,
                pid,
                accel: None,
            }
        }
    };
    Ok(outcome)
}

/// Runs QEMU interactively (serial on this terminal) with a hard time limit.
pub fn run_interactive(launch: &Launch, limit: Duration) -> Result<(), String> {
    let mut c = launch.command()?;
    let mut child = c
        .spawn()
        .map_err(|e| format!("failed to start QEMU: {e}"))?;
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                eprintln!("QEMU exited with {status}");
                return Ok(());
            }
            Ok(None) if Instant::now() >= deadline => {
                reap(&mut child);
                return Err(format!(
                    "QEMU stopped after the {}s limit (ZELQA_RUN_TIMEOUT)",
                    limit.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                reap(&mut child);
                return Err(e.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(script: &str, name: &str, timeout_ms: u64) -> Outcome {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        let log =
            std::env::temp_dir().join(format!("zelqa-fake-{}-{name}.log", std::process::id()));
        let mut none = |_| Ok(());
        let mut no_state = || Some("fake-state".to_string());
        let out = run_command(
            c,
            name,
            None,
            None,
            false,
            "fake",
            Duration::from_millis(timeout_ms),
            &log,
            &mut none,
            &mut no_state,
        )
        .unwrap();
        let _ = std::fs::remove_file(log);
        out
    }

    #[test]
    fn pass_is_detected() {
        let o = fake(
            "printf 'noise\\r\\n\\033[1mZELQA-TEST: PASS boot\\033[0m\\r\\n'",
            "boot",
            10_000,
        );
        assert!(o.passed, "{}", o.summary);
        assert!(o.log.iter().any(|l| l == "ZELQA-TEST: PASS boot"));
    }

    #[test]
    fn fail_wrong_name_silence_and_hang_all_fail() {
        let o = fake("echo 'ZELQA-TEST: FAIL boot (bad crc)'", "boot", 10_000);
        assert!(!o.passed && o.summary.contains("bad crc"), "{}", o.summary);
        let o = fake("echo 'ZELQA-TEST: PASS other'", "boot", 10_000);
        assert!(
            !o.passed && o.summary.contains("expected 'boot'"),
            "{}",
            o.summary
        );
        let o = fake("echo hello", "boot", 10_000);
        assert!(
            !o.passed && o.summary.contains("without a result"),
            "{}",
            o.summary
        );
    }

    #[test]
    fn golden_compare_accepts_match_and_rejects_difference() {
        let dir = std::env::temp_dir().join(format!("zelqa-golden-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = crate::ppm::Image {
            width: 10,
            height: 10,
            rgb: vec![9; 300],
        };
        let path = dir.join("g.png");
        std::fs::write(&path, crate::png::encode(&img)).unwrap();
        let g = Golden {
            path: path.clone(),
            channel_tolerance: 2,
            max_diff_permille: 10,
            bless: false,
            masks: Vec::new(),
        };
        g.check(&img).unwrap();
        let mut other = img.clone();
        other.rgb[0..6].copy_from_slice(&[200; 6]); // 2 of 100 pixels = 20 permille
        assert!(g.check(&other).unwrap_err().contains("differs"));
        let missing = Golden {
            path: dir.join("none.png"),
            ..g
        };
        assert!(missing.check(&img).unwrap_err().contains("ZELQA_BLESS"));
        // Blessing writes the capture, after which the same capture matches without blessing.
        let blessing = Golden {
            bless: true,
            ..missing.clone()
        };
        blessing.check(&other).unwrap();
        Golden {
            bless: false,
            ..blessing
        }
        .check(&other)
        .unwrap();
        assert!(missing.check(&img).unwrap_err().contains("differs"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn screen_check_rejects_blank_and_firmware_like_screens() {
        use crate::ppm::Image;
        let (w, h) = (640usize, 480usize);
        let blank = Image {
            width: w,
            height: h,
            rgb: vec![0; w * h * 3],
        };
        assert!(screen_content_check(&blank).unwrap_err().contains("blank"));
        // Black screen with a 'logo' of 200 colours in a corner: like the firmware boot screen.
        let mut logo = blank.clone();
        for i in 0..200 * 100 {
            let px = (i / 200) * w + i % 200;
            logo.rgb[px * 3..px * 3 + 3].copy_from_slice(&[(i % 200) as u8, 9, 9]);
        }
        assert!(screen_content_check(&logo).unwrap_err().contains("blank"));
        // Two-colour stripes: not blank, but too simple.
        let stripes = Image {
            width: w,
            height: h,
            rgb: (0..w * h)
                .flat_map(|i| if (i / w) % 2 == 0 { [0; 3] } else { [255; 3] })
                .collect(),
        };
        assert!(
            screen_content_check(&stripes)
                .unwrap_err()
                .contains("colours")
        );
        // The real test pattern passes.
        use zelqa_efi::pattern::{HEIGHT, WIDTH, pixel};
        let pat = Image {
            width: WIDTH as usize,
            height: HEIGHT as usize,
            rgb: (0..HEIGHT)
                .flat_map(|y| (0..WIDTH).flat_map(move |x| pixel(x, y, WIDTH, HEIGHT)))
                .collect(),
        };
        screen_content_check(&pat).unwrap();
    }

    #[test]
    fn expected_line_passes_only_on_exact_match() {
        let run = |script: &str| {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            let log = std::env::temp_dir().join(format!("zelqa-expect-{}.log", std::process::id()));
            let out = run_command(
                c,
                "loader-missing",
                Some("zelqa-boot: error: kernel not found"),
                None,
                false,
                "fake",
                Duration::from_secs(5),
                &log,
                &mut |_| Ok(()),
                &mut || None,
            )
            .unwrap();
            let _ = std::fs::remove_file(log);
            out
        };
        assert!(run("printf 'x\\r\\nzelqa-boot: error: kernel not found\\r\\n'").passed);
        let o = run("echo 'zelqa-boot: error: kernel not found!'");
        assert!(!o.passed, "{}", o.summary);
    }

    #[test]
    fn register_summary_keeps_location_lines() {
        let text = "CPU#0\r\n PC=000000005f639a04 X00=000000005fe1ac98 X01=0\r\nX02=1 X03=2\r\nPSTATE=80000305 N--- EL1h     FPCR=0\r\nCPU#1\r\n PC=0000000000000000 X00=0\r\n";
        assert_eq!(
            summarise_registers(text),
            "CPU#0 | PC=000000005f639a04 X00=000000005fe1ac98 X01=0 | PSTATE=80000305 N--- EL1h | CPU#1 | PC=0000000000000000 X00=0"
        );
    }

    #[test]
    fn hung_guest_times_out_and_is_killed() {
        let start = Instant::now();
        let o = fake("echo booting; exec sleep 60", "boot", 500);
        assert!(!o.passed && o.summary.contains("timeout"), "{}", o.summary);
        assert!(
            o.summary.contains("vcpu state at timeout: fake-state"),
            "{}",
            o.summary
        );
        // On timeout there is no grace period: killed right after the 0.5 s deadline.
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(process_gone(o.pid), "guest process {} still exists", o.pid);
    }

    #[test]
    fn guest_that_keeps_running_after_pass_is_killed() {
        let start = Instant::now();
        let o = fake(
            "echo 'ZELQA-TEST: PASS boot'; exec sleep 60",
            "boot",
            10_000,
        );
        assert!(o.passed, "{}", o.summary);
        assert!(o.summary.contains("killed after result"), "{}", o.summary);
        // 5 s grace period for a clean power-off, then kill; never the full 60 s.
        assert!(start.elapsed() < Duration::from_secs(15));
        assert!(process_gone(o.pid), "guest process {} still exists", o.pid);
    }

    /// True once the process has been killed and reaped (no /proc entry, not even a zombie).
    fn process_gone(pid: u32) -> bool {
        !std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}
