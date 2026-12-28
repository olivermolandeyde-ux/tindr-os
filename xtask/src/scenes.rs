// SPDX-License-Identifier: Apache-2.0
//! Host renders of the kernel's screens, compared with the same golden images the QEMU tests
//! use. So a golden is only valid if the host renderer and the kernel in QEMU produce the
//! very same pixels (integer-only drawing, D21).

use crate::arch::Arch;
use crate::ppm::Image;
use crate::qemu::Golden;
use zelqa_design::Appearance;
use zelqa_gfx::{Canvas, scenes};

/// The screen mode zelqa-boot picks under our QEMU machines (D19): x86-64 offers 1280x800,
/// the AArch64 ramfb tops out at 1024x768.
pub fn screen_size(a: Arch) -> (u32, u32) {
    match a {
        Arch::X86_64 => (1280, 800),
        Arch::Aarch64 => (1024, 768),
    }
}

/// The caption the kernel puts on its boot screen (see `kernel/src/arch/*/mod.rs`).
pub fn caption(a: Arch) -> String {
    let label = match a {
        Arch::X86_64 => "x86-64",
        Arch::Aarch64 => "AArch64",
    };
    format!("ZELQA {} · {label}", env!("CARGO_PKG_VERSION"))
}

/// What `test=panic` shows: the message and location of `kernel/src/selftest.rs`.
pub const PANIC_MESSAGE: &str = "deliberate panic requested by test=panic";
pub const PANIC_LOCATION: &str = "kernel/src/selftest.rs:7:5";
/// Boot progress the kernel shows once it is up (`BOOT_BAR_DONE` in kernel/src/main.rs).
pub const BOOT_PROGRESS: u32 = 1000;

/// Caption of the console header (`CONSOLE_TITLE` in kernel/src/screen.rs).
pub const CONSOLE_TITLE: &str = "logg";

/// The screens with golden images, by test name.
pub const SCENES: &[&str] = &[
    "boot-screen",
    "panic",
    "panic-no-uart",
    "exception-screen",
    "exception-fault",
    "screen-console",
    "screen-log",
    "gfx",
    "ui",
    "desktop",
    "desktop-empty",
    "desktop-typed",
    "desktop-typed-off",
    "desktop-typed-space",
    "desktop-moved",
    "desktop-wallpaper",
    "desktop-settings-app",
    "desktop-welcome",
    "desktop-welcome-done",
    "desktop-first-start",
    "desktop-sign-in",
    "desktop-sign-in-wrong",
    "desktop-sign-in-forgot",
    "desktop-sign-in-code",
    "desktop-settings-walls",
    "desktop-wallpaper-again",
    "desktop-settings-changed",
    "desktop-contrast",
    "desktop-app",
    "desktop-app-clicked",
    "desktop-app-closed",
    "desktop-app-reopened",
    "desktop-app-ended",
    "desktop-app-revived",
    "desktop-overview",
    "desktop-overview-chosen",
    "desktop-images",
    "desktop-terminal",
    "desktop-nett",
    "desktop-nett-start",
    "desktop-nett-home",
    "desktop-nett-list",
    "desktop-nett-tabs",
    "desktop-files",
    "desktop-files-scrolled",
    "desktop-files-reopened",
    "desktop-files-refused",
    "desktop-files-deleted",
    "desktop-control",
    "desktop-clock-before",
    "desktop-clock",
    "desktop-settings-light",
    "desktop-wifi-list",
    "desktop-wifi-joined",
    "desktop-wifi-refused",
    "desktop-settings-wifi",
    "desktop-settings-wifi-light",
    "desktop-settings-user",
    "desktop-search",
    "desktop-page",
    "desktop-large",
    "experience",
    "browser",
    "browser-article",
    "browser-form",
];

/// The kernel's log on a machine without a console UART (`test=screen-log`), line for line as
/// `kernel_main` writes it. This is the expected output of that test: if the kernel's boot log
/// changes, this changes with it (and the golden is re-blessed through `check`).
pub fn screen_log_lines(a: Arch, out: &mut impl core::fmt::Write) -> core::fmt::Result {
    let (w, h) = screen_size(a);
    writeln!(out)?;
    writeln!(
        out,
        "ZELQA kernel {} ({})",
        env!("CARGO_PKG_VERSION"),
        a.label()
    )?;
    writeln!(
        out,
        "console: no UART described by ACPI or the device tree; log on screen"
    )?;
    let extra = match a {
        Arch::Aarch64 => " console=none",
        Arch::X86_64 => "",
    };
    writeln!(out, "cmdline: \"test=screen-log{extra}\"")?;
    writeln!(out, "memory: heap online")?;
    writeln!(out, "screen: {w}x{h}, boot screen drawn")?;
    writeln!(out, "paging: lifted relocations to the higher half")?;
    writeln!(out, "paging: dropped the low identity of the kernel image")?;
    writeln!(out, "paging: own tables, W^X, higher half only")?;
    if a == Arch::X86_64 {
        // M17 T2: the AML namespace load and the INTx base from _PRT are logged
        // on every ACPI machine, including the no-UART screen-log machine.
        writeln!(out, "acpi-aml: 1 definition blocks, 260 objects")?;
        writeln!(out, "pci: INTx GSI base 10 from ACPI _PRT")?;
        writeln!(out, "pci: MCFG has 1 entries")?;
        writeln!(out, "pci: ECAM base 0xe0000000 segment 0 buses 0..=255")?;
        // Six, the SATA and SMBus functions of device 1f among them.
        writeln!(out, "pci: 6 device functions from MCFG/ECAM")?;
    }
    match a {
        Arch::X86_64 => {
            writeln!(out, "interrupt: local APIC at 0xfee00000, 8259 masked")?;
            writeln!(out, "timer: LAPIC 1 kHz tick, reference HPET 100000000 Hz")?;
        }
        Arch::Aarch64 => {
            writeln!(out, "interrupt: GIC online (device tree)")?;
            writeln!(out, "timer: generic timer, 1 kHz")?;
        }
    }
    writeln!(out, "ZELQA-TEST: PASS screen-log")
}

/// Where `desktop-input` takes hold of the front window, and where it lets go.
pub fn window_drag(desktop: &zelqa_desktop::Desktop) -> Option<((i32, i32), (i32, i32))> {
    let id = desktop.workspace().active?;
    let (x, y) = desktop.window_control_center(id, 0)?;
    Some(((x - 200, y), (x - 330, y + 90)))
}

/// The wallpaper `desktop-input` picks: one in the third line of the app, unlike the
/// default.
pub(crate) const PICKED_WALLPAPER: usize = 7;

/// Moves the front window that way, and returns where it was let go.
fn move_window(desktop: &mut zelqa_desktop::Desktop) -> Result<(i32, i32), String> {
    let (from, to) = window_drag(desktop).ok_or("the editor did not open")?;
    desktop.handle_pointer(from.0, from.1);
    desktop.drag(to.0, to.1);
    desktop.drop_window();
    Ok(to)
}

/// The pointer, and the light on what it is over.
fn pointed_at(c: &mut Canvas<'_>, desktop: &zelqa_desktop::Desktop, (x, y): (i32, i32)) {
    if let Some(light) = desktop.hover(x, y) {
        light.draw(c);
    }
    zelqa_desktop::draw_pointer_as(c, x, y, desktop.pointer_look());
}

/// What `desktop-input` has when it has typed: the editor, in its own process, opened
/// from the dock, with a few letters in the notes. Returns where the dock button is too.
fn editor_typed(w: i32, h: i32) -> Result<(Calculator, (i32, i32)), String> {
    use zelqa_desktop::{AppId, Desktop, Key};
    let mut desktop = Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Editor);
    let dock = desktop.dock_button_center(AppId::Editor);
    let package = include_bytes!("../../apps/editor/editor.zel");
    let mut editor = Calculator::start(
        desktop,
        dock,
        AppId::Editor,
        package,
        (640, 420),
        StillMachine::default(),
    )?;
    for ch in "aø Æ@ll".chars() {
        let key = match ch {
            ' ' => Key::Space,
            ch => Key::Char(ch),
        };
        editor.key(key)?;
    }
    editor.picture()?;
    Ok((editor, dock))
}

/// The desktop with the picture viewer opened from the dock, and where the button is.
fn images_desktop(w: i32, h: i32) -> Result<(Calculator, (i32, i32)), String> {
    use zelqa_desktop::{AppId, Desktop};
    let mut desktop = Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Images);
    let dock = desktop.dock_button_center(AppId::Images);
    let package = include_bytes!("../../apps/bilder/bilder.zel");
    let mut app = Calculator::start(desktop, dock, AppId::Images, package, (720, 480), {
        let mut machine = StillMachine::default();
        machine.0.borrow_mut().folders.push("/home/Bilder".into());
        for (name, data) in crate::storage::PICTURES {
            use zelqa_varde::System as _;
            let path = format!("/home/Bilder/{name}");
            machine.write(&path, data).map_err(|e| format!("{e:?}"))?;
        }
        machine
    })?;
    app.picture()?;
    Ok((app, dock))
}

/// What `app-nett` types: Tab to the address field, the address, and Enter.
pub const NETT_LINE: &str = "\t\t\t\thttp://10.0.2.2:8080/side\n";

/// What the test server gives the browser.
const NETT_FILES: [(&str, &[u8]); 4] = [
    (
        "http://10.0.2.2:8080/side",
        include_bytes!("../testdata/side.html"),
    ),
    (
        "http://10.0.2.2:8080/side.css",
        include_bytes!("../testdata/side.css"),
    ),
    (
        "http://10.0.2.2:8080/side.woff2",
        include_bytes!("../testdata/side.woff2"),
    ),
    (
        "http://10.0.2.2:8080/side.png",
        include_bytes!("../testdata/side.png"),
    ),
];

/// What `app-nett` types on the fetched page: Tab to its choice of where, and a space,
/// which opens the list.
pub const NETT_LIST: &str = "\t\t\t\t\t\t ";

/// Where `app-nett` clicks to go to the start page again, from the fetched page.
pub(crate) fn nett_home_button(w: i32, h: i32) -> Result<(i32, i32), String> {
    nett_desktop(w, h, "desktop-nett")?.0.button("tegn:hjem")
}

/// The desktop with the browser opened from the dock: on its start page, with a page
/// fetched, or back on the start page after that. Also where the pointer is.
fn nett_desktop(w: i32, h: i32, name: &str) -> Result<(Calculator, (i32, i32)), String> {
    use zelqa_desktop::{AppId, Desktop, Key};
    let mut desktop = Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Browser);
    let dock = desktop.dock_button_center(AppId::Browser);
    let package = include_bytes!("../../apps/nett/nett.zel");
    let mut app = Calculator::start(
        desktop,
        dock,
        AppId::Browser,
        package,
        (880, 620),
        StillMachine::default(),
    )?;
    let mut pointer = dock;
    if name != "desktop-nett-start" {
        for c in NETT_LINE.chars() {
            app.key(match c {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                c => Key::Char(c),
            })?;
        }
    }
    if name == "desktop-nett-list" {
        for c in NETT_LIST.chars() {
            app.key(match c {
                '\t' => Key::Tab,
                c => Key::Char(c),
            })?;
        }
    }
    if name == "desktop-nett-tabs" {
        app.desktop.set_held_keys(false, true);
        app.key(Key::Char('t'))?;
        app.desktop.set_held_keys(false, false);
    }
    if name == "desktop-nett-home" {
        pointer = app.button("tegn:hjem")?;
        app.desktop.move_over_apps(pointer.0, pointer.1);
        app.desktop.handle_pointer(pointer.0, pointer.1);
        app.desktop.app_release(pointer);
        app.hear()?;
        app.settle();
    }
    app.picture()?;
    Ok((app, pointer))
}

/// What `app-terminal` types: Tab writes out `seq`, and `^` is Page Up, which must reach the app from the
/// keyboard and show the rows that have gone past.
pub const TERMINAL_LINE: &str = "se\t1 30\n^";

/// The desktop with the terminal opened from the dock and one line run in it.
fn terminal_desktop(w: i32, h: i32) -> Result<(Calculator, (i32, i32)), String> {
    use zelqa_desktop::{AppId, Desktop, Key};
    let mut desktop = Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Terminal);
    let dock = desktop.dock_button_center(AppId::Terminal);
    let package = include_bytes!("../../apps/terminal/terminal.zel");
    let mut app = Calculator::start(
        desktop,
        dock,
        AppId::Terminal,
        package,
        (640, 460),
        StillMachine::default(),
    )?;
    for c in TERMINAL_LINE.chars() {
        app.key(match c {
            '\n' => Key::Enter,
            ' ' => Key::Space,
            '^' => Key::PageUp,
            '\t' => Key::Tab,
            c => Key::Char(c),
        })?;
    }
    app.picture()?;
    Ok((app, dock))
}

/// Where the dock button of `app` is.
pub(crate) fn dock_button(app: zelqa_desktop::AppId, w: i32, h: i32) -> (i32, i32) {
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.set_viewport(w, h);
    desktop.dock_button_center(app)
}

/// The desktop with the editor's window on it, for what must know where it is.
pub(crate) fn editor_window(w: i32, h: i32) -> Result<zelqa_desktop::Desktop, String> {
    Ok(editor_typed(w, h)?.0.desktop)
}

/// The files an app of a scene works on: in memory, `/home` empty at first, the same ones
/// when the app is opened again. What it refuses, the machine refuses too.
#[derive(Default, Clone)]
struct StillMachine(std::rc::Rc<std::cell::RefCell<Disk>>);

struct Disk {
    settings: [u32; zelqa_window::setting::NAMES.len()],
    /// The changes the app has asked for and that are not done yet.
    asked: Vec<(u8, u32)>,
    /// The texts the app has been told.
    texts: Vec<(&'static str, &'static str)>,
    folders: Vec<String>,
    files: std::collections::BTreeMap<String, Vec<u8>>,
}

impl Default for Disk {
    fn default() -> Self {
        Disk {
            settings: [0; zelqa_window::setting::NAMES.len()],
            asked: Default::default(),
            texts: Default::default(),
            folders: Default::default(),
            files: Default::default(),
        }
    }
}

impl StillMachine {
    /// Hears the desktop's settings, as the app would from the display.
    fn tell(&self, desktop: &zelqa_desktop::Desktop) {
        self.0.borrow_mut().settings = desktop.app_settings();
    }

    fn asked(&self) -> Vec<(u8, u32)> {
        std::mem::take(&mut self.0.borrow_mut().asked)
    }
}

impl zelqa_varde::System for StillMachine {
    fn progress(&mut self, _number: u32) -> u8 {
        0
    }
    fn font(&mut self, name: &str) -> Option<Vec<u8>> {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/fonts/noto-world");
        std::fs::read(std::path::Path::new(folder).join(name)).ok()
    }
    // The one page there is on this web and its style, as the test server gives them.
    fn fetch(&mut self, request: zelqa_varde::WebRequest) -> Option<u32> {
        let at = NETT_FILES.iter().position(|f| f.0 == request.url)?;
        u32::try_from(at).ok()
    }
    fn fetched(&mut self, at: u32) -> Option<Result<zelqa_varde::WebAnswer, ()>> {
        let (url, body) = NETT_FILES[at as usize];
        Some(Ok(zelqa_varde::WebAnswer {
            status: 200,
            url: url.into(),
            headers: Vec::new(),
            body: body.to_vec(),
        }))
    }
    fn setting(&mut self, name: &str) -> String {
        let disk = self.0.borrow();
        let found =
            zelqa_window::setting::key(name).and_then(|key| disk.settings.get(usize::from(key)));
        let text = disk.texts.iter().find(|(known, _)| *known == name);
        let number = found.map(|v| v.to_string());
        number
            .or(text.map(|(_, text)| text.to_string()))
            .unwrap_or_default()
    }
    fn set_setting(&mut self, name: &str, value: &str) -> bool {
        let (Some(key), Ok(value)) = (zelqa_window::setting::key(name), value.parse()) else {
            return false;
        };
        self.0.borrow_mut().asked.push((key, value));
        true
    }
    fn wall_ms(&self) -> i64 {
        0
    }
    fn monotonic_ns(&self) -> i64 {
        0
    }
    fn log(&mut self, _: &str) {}
    fn read(&mut self, path: &str) -> Result<Vec<u8>, zelqa_varde::Status> {
        let disk = self.0.borrow();
        let data = disk.files.get(path).cloned();
        data.ok_or(zelqa_varde::Status::NotFound)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), zelqa_varde::Status> {
        self.0.borrow_mut().files.insert(path.into(), data.to_vec());
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), zelqa_varde::Status> {
        let mut disk = self.0.borrow_mut();
        let below = format!("{path}/");
        let mut names = disk.folders.iter().chain(disk.files.keys());
        if names.any(|n| n.starts_with(&below)) {
            return Err(zelqa_varde::Status::Denied);
        }
        if disk.files.remove(path).is_none() {
            disk.folders.retain(|f| f != path);
        }
        Ok(())
    }
    fn list(&mut self, path: &str) -> Result<Vec<zelqa_varde::Entry>, zelqa_varde::Status> {
        let disk = self.0.borrow();
        if path != "/home" && !disk.folders.iter().any(|f| f == path) {
            return Err(zelqa_varde::Status::NotFound);
        }
        let below = |f: &str| {
            let name = f.strip_prefix(path)?.strip_prefix('/')?;
            (!name.contains('/')).then(|| name.to_string())
        };
        let entry = |name, folder, size| zelqa_varde::Entry {
            name,
            folder,
            size,
            changed: 0,
        };
        let folders = disk.folders.iter().filter_map(|f| below(f));
        let files = disk.files.iter();
        Ok(folders
            .map(|name| entry(name, true, 0))
            .chain(files.filter_map(|(f, d)| Some(entry(below(f)?, false, d.len() as u64))))
            .collect())
    }
    fn make_folder(&mut self, path: &str) -> Result<(), zelqa_varde::Status> {
        let mut disk = self.0.borrow_mut();
        if path == "/home" || disk.folders.iter().any(|f| f == path) {
            return Err(zelqa_varde::Status::Denied);
        }
        disk.folders.push(path.into());
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), zelqa_varde::Status> {
        let mut disk = self.0.borrow_mut();
        let data = disk.files.remove(from);
        let data = data.ok_or(zelqa_varde::Status::Io)?;
        disk.files.insert(to.into(), data);
        Ok(())
    }
}

/// How far `app-window` has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AppStep {
    /// The calculator opened from the dock and `7+6` typed in it.
    Typed,
    /// Its `8` clicked with the mouse.
    Clicked,
    /// Its close button clicked.
    Closed,
    /// Opened from the dock again.
    Reopened,
    /// Forced to quit from the keyboard: the process is gone, and the window with it.
    Ended,
    /// Opened once more.
    Revived,
    /// A second workspace made, and all of them shown.
    Overview,
    /// The first one chosen by clicking its card.
    Chosen,
}

/// How many clicks `desktop-input` makes in the settings app.
pub(crate) const SETTINGS_STEPS: u8 = 10;
/// The step after which the icons have been put away; the two after it turn high
/// contrast on.
pub(crate) const SETTINGS_CHANGED: u8 = 8;

/// The desktop of `desktop-input` with the Settings app in its own process: just
/// opened (`step` 0), with its page of wallpapers (1), after one is picked (2), and
/// after another (3).
/// With it, where the pointer is then.
pub fn settings_desktop(
    w: i32,
    h: i32,
    step: u8,
) -> Result<(zelqa_desktop::Desktop, (i32, i32)), String> {
    use zelqa_desktop::{AppId, Key};
    let (mut editor, _) = editor_typed(w, h)?;
    editor.key(Key::Space)?;
    let to = move_window(&mut editor.desktop)?;
    editor.hear()?;
    editor.picture()?;
    let left = (to.0, to.1 + 7);
    let mut desktop = std::mem::take(&mut editor.desktop);
    desktop.host_app(AppId::Settings);
    let dock = desktop.dock_button_center(AppId::Settings);
    let machine = StillMachine::default();
    machine.tell(&desktop);
    let package = include_bytes!("../../apps/innstillinger/innstillinger.zel");
    let mut app = Calculator::start(
        desktop,
        dock,
        AppId::Settings,
        package,
        (760, 520),
        machine.clone(),
    )?;
    app.app.refresh();
    app.picture()?;
    if step == 0 {
        return Ok((app.desktop, left));
    }
    let mut at = left;
    let picture = format!("bakgrunn:{PICKED_WALLPAPER}");
    // A second wallpaper shows that the screen follows more than the first change; then
    // another pointer, large, and the icons put away with their switch.
    let buttons = [
        "Bakgrunn",
        picture.as_str(),
        "bakgrunn:2",
        "Mus",
        "peker:1",
        "pekerstr:1:2",
        "Skrivebord",
        "",
        "Utseende",
        "",
    ];
    for button in buttons.iter().take(usize::from(step)) {
        at = match *button {
            "" => app.switch(1)?,
            button => app.button(button)?,
        };
        app.desktop.move_over_apps(at.0, at.1);
        app.desktop.handle_pointer(at.0, at.1);
        app.desktop.app_release(at);
        app.hear()?;
        // What the app asked for is done, and it is told what is so now.
        for (key, value) in machine.asked() {
            app.desktop.set_app_setting(key, value);
        }
        machine.tell(&app.desktop);
        app.app.refresh();
        app.picture()?;
    }
    let mut desktop = app.desktop;
    // With other colours every app draws again, also the editor behind.
    if step >= SETTINGS_STEPS {
        editor.desktop = desktop;
        editor.picture()?;
        desktop = editor.desktop;
    }
    Ok((desktop, at))
}

/// The password of the network that `test=wifi-page` lets in.
pub(crate) const WIFI_PASSWORD: &str = "hemmelig1";

/// What `wifi-page` sees: the page about Wi-Fi with what the pretending driver lists, and
/// with `joined` its network joined. With it, where the pointer was clicked on the way.
pub(crate) fn wifi_desktop(
    w: i32,
    h: i32,
    joined: bool,
) -> Result<(zelqa_desktop::Desktop, Vec<(i32, i32)>), String> {
    use zelqa_desktop::{AppId, Key};
    use zelqa_window::setting;
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Settings);
    let dock = desktop.dock_button_center(AppId::Settings);
    let machine = StillMachine::default();
    let tell = |desktop: &zelqa_desktop::Desktop, joined: bool| {
        machine.tell(desktop);
        let mut disk = machine.0.borrow_mut();
        disk.settings[usize::from(setting::WIFI)] = 6;
        let list = "46\t3\t100\tBlåbærstua\n72\t0\t11\tKafé gjest\n88\t5\t1\tNabonett\n";
        disk.texts = vec![("nettverk", list)];
        if joined {
            disk.texts.push(("nettstatus", "2\nBlåbærstua"));
            disk.texts.push(("nettlogg", "---- pretended 1"));
        }
    };
    tell(&desktop, false);
    desktop.set_wifi_sign(Some(zelqa_desktop::WifiSign::Alone));
    let mut app = Calculator::start(
        desktop,
        dock,
        AppId::Settings,
        include_bytes!("../../apps/innstillinger/innstillinger.zel"),
        (760, 520),
        machine.clone(),
    )?;
    app.app.refresh();
    app.picture()?;
    let mut clicks = vec![dock];
    let done = |app: &mut Calculator, joined: bool| -> Result<(), String> {
        app.hear()?;
        for (key, value) in machine.asked() {
            app.desktop.set_app_setting(key, value);
        }
        tell(&app.desktop, joined);
        app.app.refresh();
        app.picture()
    };
    let buttons: &[&str] = if joined {
        &["Wi-Fi", "Koble til", ""]
    } else {
        &["Wi-Fi"]
    };
    for button in buttons {
        let at = app.button(button)?;
        clicks.push(at);
        app.desktop.move_over_apps(at.0, at.1);
        app.desktop.handle_pointer(at.0, at.1);
        app.desktop.app_release(at);
        done(&mut app, false)?;
    }
    if joined {
        for c in WIFI_PASSWORD.chars() {
            app.key(Key::Char(c))?;
        }
        app.key(Key::Enter)?;
        done(&mut app, true)?;
        app.desktop
            .set_wifi_sign(Some(zelqa_desktop::WifiSign::Joined));
    }
    Ok((app.desktop, clicks))
}

/// One page of the Settings app on a machine with a Wi-Fi card and a signed-in user.
fn settings_page_desktop(
    w: i32,
    h: i32,
    page: &str,
    dark: bool,
    refused: bool,
) -> Result<zelqa_desktop::Desktop, String> {
    use zelqa_desktop::AppId;
    use zelqa_window::{field, setting};
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.set_viewport(w, h);
    desktop.set_app_setting(setting::DARK, u32::from(dark));
    desktop.offer_salt(*b"ZELQA test salt!");
    desktop.said(field::NAME, "Oliver");
    desktop.said(field::PASSWORD, crate::storage::PASSWORD);
    desktop.make_user();
    desktop.load_mail(&format!("maskin={}\nepost=ola@x.no\n", "a1".repeat(16)));
    desktop.host_app(AppId::Settings);
    let machine = StillMachine::default();
    let tell = |desktop: &zelqa_desktop::Desktop| {
        machine.tell(desktop);
        let mut disk = machine.0.borrow_mut();
        for (key, value) in [
            (setting::WIFI, 6),
            (setting::WIFI_REVISION, 0x461),
            (setting::WIFI_RADIO, 0x2011_2200),
            (setting::STORAGE, 1),
        ] {
            disk.settings[usize::from(key)] = value;
        }
        if refused {
            disk.texts = vec![
                ("nettverk", "46\t3\t100\tBlåbærstua\n61\t4\t6\tHytta 2G\n"),
                ("nettstatus", "8\nBlåbærstua"),
                ("nettlogg", "stands 5"),
            ];
            return;
        }
        disk.texts = vec![
            ("epostadresse", "ola@x.no"),
            (
                "nettverk",
                "46\t3\t100\tBlåbærstua\n61\t4\t6\tHytta 2G\n72\t0\t11\tKafé gjest\n78\t3\t36\tNabonett\n88\t3\t1\tTelefon\n90\t3\t1\tLangt borte\n",
            ),
        ];
    };
    tell(&desktop);
    desktop.set_wifi_sign(Some(zelqa_desktop::WifiSign::Alone));
    let dock = desktop.dock_button_center(AppId::Settings);
    let package = include_bytes!("../../apps/innstillinger/innstillinger.zel");
    let mut app = Calculator::start(
        desktop,
        dock,
        AppId::Settings,
        package,
        (760, 520),
        machine.clone(),
    )?;
    app.app.set_appearance(dark);
    app.app.refresh();
    app.picture()?;
    let at = app.button(page)?;
    app.desktop.move_over_apps(at.0, at.1);
    app.desktop.handle_pointer(at.0, at.1);
    app.desktop.app_release(at);
    app.hear()?;
    for (key, value) in machine.asked() {
        app.desktop.set_app_setting(key, value);
    }
    tell(&app.desktop);
    app.app.refresh();
    app.picture()?;
    Ok(app.desktop)
}

/// The welcome of the Settings app, reached from a bare desktop: the dock, the page
/// about ZELQA and its button, and then Enter `enters` times. With it, where the
/// pointer was clicked on the way.
pub(crate) fn welcome_desktop(
    w: i32,
    h: i32,
    enters: usize,
) -> Result<(zelqa_desktop::Desktop, Vec<(i32, i32)>), String> {
    use zelqa_desktop::{AppId, Key};
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Settings);
    let dock = desktop.dock_button_center(AppId::Settings);
    let machine = StillMachine::default();
    machine.tell(&desktop);
    let package = include_bytes!("../../apps/innstillinger/innstillinger.zel");
    let mut app = Calculator::start(
        desktop,
        dock,
        AppId::Settings,
        package,
        (760, 520),
        machine.clone(),
    )?;
    app.app.refresh();
    app.picture()?;
    let mut clicks = vec![dock];
    // What the app asked for is done, and it is told what is so now.
    let done = |app: &mut Calculator| -> Result<(), String> {
        app.hear()?;
        for (key, value) in machine.asked() {
            app.desktop.set_app_setting(key, value);
        }
        machine.tell(&app.desktop);
        app.app.refresh();
        app.picture()
    };
    for button in ["Om ZELQA", "Vis velkomsten"] {
        let at = app.button(button)?;
        clicks.push(at);
        app.desktop.move_over_apps(at.0, at.1);
        app.desktop.handle_pointer(at.0, at.1);
        app.desktop.app_release(at);
        done(&mut app)?;
    }
    for _ in 0..enters {
        app.key(Key::Enter)?;
        done(&mut app)?;
    }
    Ok((app.desktop, clicks))
}

/// What a new data disk shows: the welcome that came by itself, the pointer not yet moved.
fn first_start_desktop(w: i32, h: i32) -> Result<zelqa_desktop::Desktop, String> {
    use zelqa_desktop::AppId;
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Settings);
    let at_start = desktop.kept_settings();
    desktop.start_with(None, &at_start);
    let machine = StillMachine::default();
    machine.tell(&desktop);
    let package = include_bytes!("../../apps/innstillinger/innstillinger.zel");
    let middle = (w / 2, h / 2);
    let mut app = Calculator::start(
        desktop,
        middle,
        AppId::Settings,
        package,
        (760, 520),
        machine,
    )?;
    app.app.refresh();
    app.picture()?;
    Ok(app.desktop)
}

/// A machine with a user, locked; after `wrong` was typed and entered, when there is one.
fn sign_in_desktop(w: i32, h: i32, wrong: &str) -> Result<zelqa_desktop::Desktop, String> {
    use zelqa_desktop::Key;
    let user = zelqa_user::User::new("Oliver", crate::storage::PASSWORD, *b"ZELQA test salt!")
        .map_err(|e| format!("make the user: {e:?}"))?;
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.set_viewport(w, h);
    // The picture the disk of the `login` test has chosen.
    desktop.set_app_setting(zelqa_window::setting::USER, 1);
    if wrong == "glemt" || wrong == "kode" {
        // An address confirmed before, so that a code can be sent to it.
        desktop.load_mail(&format!("maskin={}\nepost=ola@x.no\n", "a1".repeat(16)));
    }
    desktop.load_user(&user.record());
    if !wrong.is_empty() {
        // "glemt": three wrong ones, and then the link that comes after them.
        let asks = wrong == "glemt" || wrong == "kode";
        let tries = if asks { 3 } else { 1 };
        for _ in 0..tries {
            for key in wrong.chars().map(Key::Char).chain([Key::Enter]) {
                desktop.handle(key);
            }
        }
        if asks {
            let at = desktop.sign_in_forgot_center();
            desktop.handle_pointer(at.0, at.1);
        }
        if wrong == "kode" {
            // Sent for, answered, and half the code written.
            desktop.handle(Key::Enter);
            desktop.account_request();
            desktop.account_reply(200, b"{\"ok\": true}");
            for c in "4821".chars() {
                desktop.handle(Key::Char(c));
            }
        }
    }
    Ok(desktop)
}

/// A Varde app as the display service and its process have it between them.
struct Calculator {
    id: zelqa_desktop::AppId,
    desktop: zelqa_desktop::Desktop,
    app: zelqa_varde::App,
    /// The inside of the window.
    size: (i32, i32),
}

impl Calculator {
    fn open(desktop: zelqa_desktop::Desktop, at: (i32, i32)) -> Result<Self, String> {
        let package = include_bytes!("../../apps/kalkulator/kalkulator.zel");
        Self::start(
            desktop,
            at,
            zelqa_desktop::AppId::Calculator,
            package,
            (320, 0),
            StillMachine::default(),
        )
    }

    /// Opens `id` from the dock at `at`; a height of 0 is as high as its views are.
    fn start(
        mut desktop: zelqa_desktop::Desktop,
        at: (i32, i32),
        id: zelqa_desktop::AppId,
        package: &[u8],
        (width, high): (i32, i32),
        machine: StillMachine,
    ) -> Result<Self, String> {
        desktop.handle_pointer(at.0, at.1);
        desktop.app_release(at);
        let mut app = zelqa_varde::App::load(package, "/home", Box::new(machine))?;
        app.start();
        let high = match high {
            0 => {
                app.resize(width, 4000, 1);
                app.natural_height()
            }
            high => high,
        };
        desktop.set_app_size(id, width, high);
        let mut out = Self {
            id,
            desktop,
            app,
            size: (0, 0),
        };
        out.hear()?;
        out.settle();
        Ok(out)
    }

    /// A key on the keyboard, to the window in front.
    fn key(&mut self, key: zelqa_desktop::Key) -> Result<(), String> {
        self.desktop.handle(key);
        self.hear()?;
        self.settle();
        Ok(())
    }

    /// Hands the app the answers it waits for.
    fn settle(&mut self) {
        for _ in 0..8 {
            self.app.tick();
        }
    }

    /// Gives the app what the desktop has for it.
    fn hear(&mut self) -> Result<(), String> {
        use zelqa_desktop::Key;
        use zelqa_desktop::hosted::{AppEvent, AppPointer};
        for event in self.desktop.app_events() {
            match event {
                AppEvent::Size { w, h, k, .. } => {
                    self.size = (w, h);
                    self.app.resize(w, h, k);
                }
                AppEvent::Key {
                    key, shift, ctrl, ..
                } => {
                    let key = match key {
                        Key::Char(c) => zelqa_varde::Key::Char(c),
                        Key::Space => zelqa_varde::Key::Char(' '),
                        Key::Enter => zelqa_varde::Key::Enter,
                        Key::Backspace => zelqa_varde::Key::Backspace,
                        Key::PageUp => zelqa_varde::Key::PageUp,
                        Key::Tab => zelqa_varde::Key::Tab,
                        other => return Err(format!("the scene has no {other:?}")),
                    };
                    let mods = zelqa_varde::Mods {
                        shift,
                        ctrl,
                        alt: false,
                    };
                    self.app.input(zelqa_varde::Input::Key(key, mods));
                }
                // As the app's process and the display do it between them.
                AppEvent::Describe(app) => {
                    let text = zelqa_varde::a11y::lines(&self.app.describe());
                    let mut told = zelqa_window::Told::default();
                    for piece in zelqa_window::described(text.as_bytes()) {
                        let Some(zelqa_window::FromApp::Described { last, len, data }) =
                            zelqa_window::FromApp::decode(&piece.encode())
                        else {
                            return Err("a piece was not understood".into());
                        };
                        if let Some(text) = told.take(last, &data[..usize::from(len)]) {
                            self.desktop.set_app_description(app, text);
                        }
                    }
                }
                AppEvent::Wheel { x, y, dy, .. } => {
                    self.app.input(zelqa_varde::Input::Scroll { x, y, dy });
                }
                AppEvent::Pointer { what, x, y, .. } => {
                    let kind = match what {
                        AppPointer::Move => zelqa_varde::PointerKind::Move,
                        AppPointer::Down => zelqa_varde::PointerKind::Down,
                        AppPointer::Up => zelqa_varde::PointerKind::Up,
                        AppPointer::Leave => zelqa_varde::PointerKind::Leave,
                    };
                    self.app.input(zelqa_varde::Input::Pointer { kind, x, y });
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn picture(&mut self) -> Result<(), String> {
        let (w, h) = self.size;
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w as u32, h as u32).ok_or("bad app size")?;
        let settings = self.desktop.app_settings();
        let high = settings[usize::from(zelqa_window::setting::CONTRAST)];
        let appearance = match settings[usize::from(zelqa_window::setting::DARK)] {
            0 => Appearance::Light,
            _ => Appearance::Dark,
        };
        let palette = appearance.with_contrast(high == 1).palette();
        c.fill(palette.surface);
        self.app.draw(&mut c, palette);
        let taken = self.desktop.set_app_picture(self.id, w, h, &px);
        taken
            .then_some(())
            .ok_or_else(|| "the picture was not taken".into())
    }

    /// Where on the screen switch number `n` of the app is.
    fn switch(&self, n: usize) -> Result<(i32, i32), String> {
        let (x, y) = self.app.switch_centre(n).ok_or("no switch")?;
        let (left, top) = self.inside()?;
        Ok((left + x, top + y))
    }

    /// Where on the screen the inside of the window begins.
    fn inside(&self) -> Result<(i32, i32), String> {
        let id = self.desktop.workspace().active.ok_or("no window")?;
        let (x, y) = self
            .desktop
            .window_control_center(id, 2)
            .ok_or("no close button")?;
        Ok((x + 22 - self.size.0 - 1, y + 21))
    }

    /// Where on the screen the button with this text is.
    fn button(&self, text: &str) -> Result<(i32, i32), String> {
        let id = self.desktop.workspace().active.ok_or("no window")?;
        // The window's close button is at a known place in its title bar, which gives
        // where its inside begins.
        let (x, y) = self
            .desktop
            .window_control_center(id, 2)
            .ok_or("no close button")?;
        let (bx, by) = match text {
            "" => self.app.field_centre().ok_or("no field")?,
            AREA => self.app.area_centre().ok_or("no text area")?,
            text => self
                .app
                .button_centre(text)
                .ok_or_else(|| format!("no button {text}"))?,
        };
        let (left, top) = (x + 22 - self.size.0 - 1, y + 21);
        Ok((left + bx, top + by))
    }
}

/// The desktop at `step`, and where the pointer is then.
pub fn calculator_desktop(
    w: i32,
    h: i32,
    step: AppStep,
) -> Result<(zelqa_desktop::Desktop, (i32, i32)), String> {
    use zelqa_desktop::{AppId, Desktop, Key};
    let mut desktop = Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Calculator);
    let dock = desktop.dock_button_center(AppId::Calculator);
    let mut calc = Calculator::open(desktop, dock)?;
    for key in [Key::Char('7'), Key::Char('+'), Key::Char('6'), Key::Enter] {
        calc.desktop.handle(key);
    }
    calc.hear()?;
    calc.picture()?;
    if step == AppStep::Typed {
        return Ok((calc.desktop, dock));
    }
    let eight = calc.button("8")?;
    calc.desktop.move_over_apps(eight.0, eight.1);
    calc.desktop.handle_pointer(eight.0, eight.1);
    calc.desktop.app_release(eight);
    calc.hear()?;
    calc.picture()?;
    if step == AppStep::Clicked {
        return Ok((calc.desktop, eight));
    }
    let id = calc.desktop.workspace().active.ok_or("no window")?;
    let close = calc
        .desktop
        .window_control_center(id, 2)
        .ok_or("no close button")?;
    calc.desktop.handle_pointer(close.0, close.1);
    calc.hear()?;
    if step == AppStep::Closed {
        return Ok((calc.desktop, close));
    }
    let mut again = Calculator::open(calc.desktop, dock)?;
    again.picture()?;
    if step == AppStep::Reopened {
        return Ok((again.desktop, dock));
    }
    again.desktop.set_held_keys(true, true);
    again.desktop.handle(Key::Escape);
    for event in again.desktop.app_events() {
        let zelqa_desktop::hosted::AppEvent::ForceQuit(app) = event else {
            return Err(format!("{event:?} instead of a forced quit"));
        };
        // As the display does once it hears that the process has ended.
        again.desktop.app_ended(app);
    }
    again.desktop.app_events();
    if step == AppStep::Ended {
        return Ok((again.desktop, dock));
    }
    let mut revived = Calculator::open(again.desktop, dock)?;
    revived.picture()?;
    if step == AppStep::Revived {
        return Ok((revived.desktop, dock));
    }
    let mut desktop = revived.desktop;
    let plus = desktop.new_workspace_button_center();
    desktop.handle_pointer(plus.0, plus.1);
    desktop.app_release(plus);
    desktop.set_held_keys(false, true);
    desktop.set_held_alt(true);
    desktop.handle(Key::Up);
    desktop.app_events();
    if step == AppStep::Overview {
        return Ok((desktop, plus));
    }
    let card = desktop.overview_card(0).ok_or("no card")?;
    let at = (card.x + card.w / 2, card.y + card.h / 2);
    desktop.handle_pointer(at.0, at.1);
    desktop.app_release(at);
    desktop.app_events();
    Ok((desktop, at))
}

/// The area for text, where a button's name is asked for.
const AREA: &str = "\n";

/// The pictures `app-files` stops at, in the order it gets to them.
pub const FILES_SCENES: [&str; 5] = [
    "desktop-files",
    "desktop-files-scrolled",
    "desktop-files-reopened",
    "desktop-files-refused",
    "desktop-files-deleted",
];

/// One thing the runner does to the machine, or looks for.
pub enum Act {
    Click((i32, i32)),
    /// Keys, by the names QEMU has for them.
    Keys(Vec<String>),
    /// Notches of the wheel towards what is above, where the pointer is.
    WheelUp(u32),
    /// The window was closed: the app's process has to be stopped.
    Stopped,
    See(&'static str),
}

/// The file manager and what has been done to it.
struct Files {
    app: Calculator,
    machine: StillMachine,
    dock: (i32, i32),
    pointer: (i32, i32),
    acts: Vec<Act>,
}

impl Files {
    fn start(
        desktop: zelqa_desktop::Desktop,
        dock: (i32, i32),
        machine: StillMachine,
    ) -> Result<Calculator, String> {
        let package = include_bytes!("../../apps/filer/filer.zel");
        let id = zelqa_desktop::AppId::Files;
        Calculator::start(desktop, dock, id, package, (860, 560), machine)
    }

    fn click(&mut self, at: (i32, i32)) -> Result<(), String> {
        self.app.desktop.move_over_apps(at.0, at.1);
        self.app.desktop.handle_pointer(at.0, at.1);
        self.app.desktop.app_release(at);
        self.app.hear()?;
        self.app.settle();
        // The app has its picture at all times, as it does on the machine.
        self.app.picture()?;
        self.pointer = at;
        self.acts.push(Act::Click(at));
        Ok(())
    }

    fn press(&mut self, button: &str) -> Result<(), String> {
        let at = self.app.button(button)?;
        self.click(at)
    }

    /// Turns the wheel `notches` towards what is above.
    fn wheel_up(&mut self, notches: u32) -> Result<(), String> {
        for _ in 0..notches {
            self.app.desktop.wheel(self.pointer.0, self.pointer.1, 1);
            self.app.hear()?;
        }
        self.app.settle();
        self.app.picture()?;
        self.acts.push(Act::WheelUp(notches));
        Ok(())
    }

    /// Types small letters; `<` rubs out.
    fn write(&mut self, text: &str) -> Result<(), String> {
        use zelqa_desktop::Key;
        let mut keys = Vec::new();
        for c in text.chars() {
            let (key, name) = match c {
                '<' => (Key::Backspace, "backspace".to_string()),
                '\n' => (Key::Enter, "ret".to_string()),
                c => (Key::Char(c), c.to_string()),
            };
            self.app.desktop.handle(key);
            self.app.hear()?;
            self.app.settle();
            keys.push(name);
        }
        self.app.picture()?;
        self.acts.push(Act::Keys(keys));
        Ok(())
    }

    /// Closes the window and opens the app from the dock again.
    fn reopen(mut self) -> Result<Self, String> {
        let id = self.app.desktop.workspace().active.ok_or("no window")?;
        let close = self
            .app
            .desktop
            .window_control_center(id, 2)
            .ok_or("no close button")?;
        self.app.desktop.handle_pointer(close.0, close.1);
        self.app.hear()?;
        self.acts.push(Act::Click(close));
        self.acts.push(Act::Stopped);
        self.app = Self::start(self.app.desktop, self.dock, self.machine.clone())?;
        self.app.picture()?;
        self.pointer = self.dock;
        self.acts.push(Act::Click(self.dock));
        Ok(self)
    }
}

/// A desktop, where its pointer is, and what led there.
pub type FilesScene = (zelqa_desktop::Desktop, (i32, i32), Vec<Act>);

/// The file manager used up to the picture `until`: a folder is made, a file in it written,
/// found again after the window has been closed, renamed and removed, and a folder with
/// something in it is kept.
pub fn files_desktop(w: i32, h: i32, until: &str) -> Result<FilesScene, String> {
    use zelqa_desktop::{AppId, Desktop};
    let mut desktop = Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Files);
    let dock = desktop.dock_button_center(AppId::Files);
    let machine = StillMachine::default();
    let mut files = Files {
        app: Files::start(desktop, dock, machine.clone())?,
        machine,
        dock,
        pointer: dock,
        acts: vec![Act::Click(dock)],
    };
    macro_rules! see {
        ($name:expr) => {
            files.acts.push(Act::See($name));
            if until == $name {
                return Ok((files.app.desktop, files.pointer, files.acts));
            }
        };
    }
    files.press("")?;
    files.write("dok")?;
    files.press("Ny mappe")?;
    see!("desktop-files");
    // Into the folder; a file made there and written in.
    files.press("dok")?;
    files.press("dok")?;
    files.press("")?;
    files.write("a")?;
    files.press("Ny fil")?;
    files.press("a")?;
    files.press(AREA)?;
    files.write("hei")?;
    // More lines than the field shows, and back up to the first with two fingers.
    files.write(&"\n".repeat(30))?;
    files.wheel_up(12)?;
    see!("desktop-files-scrolled");
    // What a new process finds is what is on the disk.
    files = files.reopen()?;
    files.press("dok")?;
    files.press("dok")?;
    files.press("a")?;
    see!("desktop-files-reopened");
    files.press("")?;
    files.write("<b")?;
    files.press("Gi nytt navn")?;
    files.press("‹")?;
    files.press("dok")?;
    files.press("Slett")?;
    files.press("Til papirkurven")?;
    see!("desktop-files-refused");
    files.press("dok")?;
    files.press("b")?;
    files.press("Slett")?;
    files.press("Til papirkurven")?;
    see!("desktop-files-deleted");
    Err(format!("the scene never gets to {until}"))
}

/// Renders scene `name` for `a` exactly as the kernel draws it.
pub fn render(a: Arch, name: &str) -> Result<Image, String> {
    // One scene at twice the size: what a large screen shows.
    let (w, h) = if name == "desktop-large" {
        (2560, 1440)
    } else {
        screen_size(a)
    };
    let mut px = vec![0u32; w as usize * h as usize];
    let mut c = Canvas::new(&mut px, w, h).ok_or("bad canvas size")?;
    let cap = caption(a);
    match name {
        "boot-screen" => scenes::boot_screen(
            &mut c,
            &scenes::BootScreen {
                appearance: Appearance::Dark,
                caption: &cap,
                progress: BOOT_PROGRESS,
            },
        ),
        "panic" | "panic-no-uart" => scenes::panic_screen(
            &mut c,
            &scenes::PanicScreen {
                appearance: Appearance::Dark,
                message: PANIC_MESSAGE,
                location: PANIC_LOCATION,
                serial: name == "panic",
                exception: None,
            },
        ),
        "exception-screen" | "exception-fault" => {
            let fault = name == "exception-fault";
            let mut x86 = [scenes::Reg { name: "", value: 0 }; 21];
            let mut a64 = [scenes::Reg { name: "", value: 0 }; 36];
            let info = exception_info(a, fault, &mut x86, &mut a64);
            scenes::panic_screen(
                &mut c,
                &scenes::PanicScreen {
                    appearance: Appearance::Dark,
                    message: info.kind,
                    location: "",
                    serial: true,
                    exception: Some(info),
                },
            )
        }
        "screen-console" => {
            let mut lines = scenes::ConsoleLines::new();
            scenes::write_console_test(&mut lines).map_err(|e| e.to_string())?;
            scenes::console_screen(
                &mut c,
                &scenes::ConsoleScreen {
                    appearance: Appearance::Dark,
                    title: CONSOLE_TITLE,
                    caption: &cap,
                },
                lines.lines(),
            )
        }
        "screen-log" => {
            let mut lines = scenes::ConsoleLines::new();
            screen_log_lines(a, &mut lines).map_err(|e| e.to_string())?;
            scenes::console_screen(
                &mut c,
                &scenes::ConsoleScreen {
                    appearance: Appearance::Dark,
                    title: CONSOLE_TITLE,
                    caption: &cap,
                },
                lines.lines(),
            )
        }
        "gfx" => zelqa_gfx::showcase::vector_showcase(&mut c),
        "ui" => zelqa_ui::ui_scene(&mut c),
        "desktop" => zelqa_desktop::desktop_scene(&mut c),
        // What a normal boot shows: the display service's first frame.
        // The clock is masked out except in the two scenes that are about it.
        "desktop-empty" | "desktop-clock-before" | "desktop-clock" => {
            let mut desktop = zelqa_desktop::Desktop::new();
            desktop.set_viewport(c.width(), c.height());
            // Sunday 15 November 2026, as in the reference pictures.
            let minute = if name == "desktop-clock-before" {
                12
            } else {
                13
            };
            desktop.set_wall_seconds(1_794_700_800 + minute * 60);
            desktop.render(&mut c);
        }
        // What `desktop-input` must end on: the editor opened from the dock by
        // a click, a few typed letters, and the pointer where it clicked. Then the same
        // while the caret is hidden, and after one more space.
        "desktop-typed" | "desktop-typed-off" | "desktop-typed-space" | "desktop-moved" => {
            let drawn = editor_typed(c.width(), c.height()).and_then(|(mut editor, mut at)| {
                if name == "desktop-typed-off" {
                    editor.app.show_caret(false);
                } else if name != "desktop-typed" {
                    editor.key(zelqa_desktop::Key::Space)?;
                }
                if name == "desktop-moved" {
                    let to = move_window(&mut editor.desktop)?;
                    editor.hear()?;
                    at = (to.0, to.1 + 7);
                }
                editor.picture()?;
                editor.desktop.render(&mut c);
                pointed_at(&mut c, &editor.desktop, at);
                Ok(())
            });
            drawn.unwrap_or_else(|why| panic!("{name}: {why}"));
        }
        // Where `desktop-input` goes next: the Settings app, its page of wallpapers and
        // a click on one of them.
        "desktop-settings-app"
        | "desktop-settings-walls"
        | "desktop-wallpaper"
        | "desktop-wallpaper-again"
        | "desktop-settings-changed"
        | "desktop-contrast" => {
            let step = match name {
                "desktop-settings-app" => 0,
                "desktop-settings-walls" => 1,
                "desktop-wallpaper" => 2,
                "desktop-wallpaper-again" => 3,
                "desktop-settings-changed" => SETTINGS_CHANGED,
                _ => SETTINGS_STEPS,
            };
            let (desktop, (x, y)) = settings_desktop(c.width(), c.height(), step)?;
            desktop.render(&mut c);
            pointed_at(&mut c, &desktop, (x, y));
        }
        // What `app-welcome` sees: the greeting, and the last step after Enter nine times.
        "desktop-welcome" | "desktop-welcome-done" => {
            let enters = if name == "desktop-welcome" { 0 } else { 9 };
            let (desktop, clicks) = welcome_desktop(c.width(), c.height(), enters)?;
            desktop.render(&mut c);
            pointed_at(&mut c, &desktop, clicks[clicks.len() - 1]);
        }
        "desktop-sign-in"
        | "desktop-sign-in-wrong"
        | "desktop-sign-in-forgot"
        | "desktop-sign-in-code" => {
            let wrong = match name {
                "desktop-sign-in" => "",
                "desktop-sign-in-wrong" => "feil",
                "desktop-sign-in-forgot" => "glemt",
                _ => "kode",
            };
            let desktop = sign_in_desktop(c.width(), c.height(), wrong)?;
            desktop.render(&mut c);
        }
        "desktop-first-start" => {
            let desktop = first_start_desktop(c.width(), c.height())?;
            desktop.render(&mut c);
        }
        // A Varde app in its own process, after a sum has been typed in it; then the
        // desktop after its close button.
        "desktop-app"
        | "desktop-app-clicked"
        | "desktop-app-closed"
        | "desktop-app-reopened"
        | "desktop-app-ended"
        | "desktop-app-revived"
        | "desktop-overview"
        | "desktop-overview-chosen" => {
            let step = match name {
                "desktop-app" => AppStep::Typed,
                "desktop-app-clicked" => AppStep::Clicked,
                "desktop-app-closed" => AppStep::Closed,
                "desktop-app-ended" => AppStep::Ended,
                "desktop-app-revived" => AppStep::Revived,
                "desktop-overview" => AppStep::Overview,
                "desktop-overview-chosen" => AppStep::Chosen,
                _ => AppStep::Reopened,
            };
            let (desktop, at) = calculator_desktop(c.width(), c.height(), step)?;
            desktop.render(&mut c);
            pointed_at(&mut c, &desktop, at);
        }
        // What `app-images` ends on: the picture viewer with the pictures of its data disk.
        "desktop-images" => {
            let drawn = images_desktop(c.width(), c.height()).map(|(app, at)| {
                app.desktop.render(&mut c);
                pointed_at(&mut c, &app.desktop, at);
            });
            drawn.unwrap_or_else(|why| panic!("{name}: {why}"));
        }
        // What `app-terminal` ends on: the terminal after a line has been run.
        "desktop-terminal" => {
            let drawn = terminal_desktop(c.width(), c.height()).map(|(app, at)| {
                app.desktop.render(&mut c);
                pointed_at(&mut c, &app.desktop, at);
            });
            drawn.unwrap_or_else(|why| panic!("{name}: {why}"));
        }
        "desktop-nett" | "desktop-nett-start" | "desktop-nett-home" | "desktop-nett-list"
        | "desktop-nett-tabs" => {
            let drawn = nett_desktop(c.width(), c.height(), name).map(|(app, at)| {
                app.desktop.render(&mut c);
                pointed_at(&mut c, &app.desktop, at);
            });
            drawn.unwrap_or_else(|why| panic!("{name}: {why}"));
        }
        n if FILES_SCENES.contains(&n) => {
            let (desktop, at, _) = files_desktop(c.width(), c.height(), n)?;
            desktop.render(&mut c);
            pointed_at(&mut c, &desktop, at);
        }
        // The control center over an open window.
        "desktop-control" => {
            let mut desktop = zelqa_desktop::demo_desktop();
            desktop.set_viewport(c.width(), c.height());
            desktop.dismiss_notifications();
            let (x, y) = desktop.control_button_center();
            desktop.handle_pointer(x, y);
            desktop.render(&mut c);
        }
        // The search field with a word that finds apps, settings and files.
        "desktop-search" => {
            let mut desktop = zelqa_desktop::Desktop::new();
            desktop.set_viewport(c.width(), c.height());
            desktop.toggle_search();
            for ch in "b".chars() {
                desktop.handle(zelqa_desktop::Key::Char(ch));
            }
            desktop.render(&mut c);
        }
        // A page of Settings: a backup that has just been made and checked.
        "desktop-page" => {
            let mut desktop = zelqa_desktop::Desktop::new();
            desktop.set_viewport(c.width(), c.height());
            desktop.click_tool(zelqa_desktop::control::Tool::Backup);
            for slot in [0, 1] {
                let (x, y) = desktop.backup_action_center(slot).ok_or("no backup page")?;
                desktop.handle_pointer(x, y);
            }
            desktop.render(&mut c);
        }
        // Settings and the control center at scale 2, over a plain colour: the picture
        // stays small, and the wallpaper is covered by the other scenes.
        "desktop-large" => {
            let mut desktop = zelqa_desktop::Desktop::new();
            desktop.set_viewport(c.width(), c.height());
            desktop.set_wall_seconds(1_794_700_800);
            desktop.open_app(zelqa_desktop::AppId::Settings);
            desktop.toggle_control();
            c.fill(zelqa_design::Color::rgb(0x70, 0x68, 0x58));
            desktop.render_over(&mut c);
        }
        "desktop-wifi-list" | "desktop-wifi-joined" => {
            let joined = name == "desktop-wifi-joined";
            let (desktop, clicks) = wifi_desktop(c.width(), c.height(), joined)?;
            desktop.render(&mut c);
            pointed_at(&mut c, &desktop, clicks[clicks.len() - 1]);
        }
        "desktop-settings-wifi"
        | "desktop-wifi-refused"
        | "desktop-settings-wifi-light"
        | "desktop-settings-user" => {
            let page = if name == "desktop-settings-user" {
                "Bruker"
            } else {
                "Wi-Fi"
            };
            let dark = !name.ends_with("light");
            let refused = name == "desktop-wifi-refused";
            settings_page_desktop(c.width(), c.height(), page, dark, refused)?.render(&mut c);
        }
        // Settings in the light theme.
        "desktop-settings-light" => {
            let mut desktop = zelqa_desktop::Desktop::new();
            desktop.set_viewport(c.width(), c.height());
            let (x, y) = desktop.dock_button_center(zelqa_desktop::AppId::Settings);
            desktop.handle_pointer(x, y);
            desktop.handle(zelqa_desktop::Key::Enter);
            let (x, y) = desktop.control_button_center();
            desktop.handle_pointer(x, y);
            desktop.render(&mut c);
        }
        "experience" => zelqa_desktop::experience_scene(&mut c),
        "browser" => zelqa_desktop::browser_scene(&mut c),
        "browser-article" => zelqa_desktop::browser_article_scene(&mut c),
        "browser-form" => zelqa_desktop::browser_form_scene(&mut c),
        other => return Err(format!("no scene named {other:?}")),
    }
    let rgb = px
        .iter()
        .flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
        .collect();
    Ok(Image {
        width: w as usize,
        height: h as usize,
        rgb,
    })
}

/// Renders every scene for every architecture and compares (or, with `bless`, writes) the
/// goldens in `docs/golden/<arch>/<scene>.png`. Also saves the renders under `build/`.
///
/// Exception goldens (`exception-screen`, `exception-fault`) are captures of a real
/// trap in QEMU (D40). The host renderer draws placeholders in the load-dependent
/// glyph boxes; those rectangles are masked. `bless` here never overwrites them —
/// bless those with `ZELQA_BLESS=1 cargo xtask test`.
pub fn check(arches: &[Arch], bless: bool) -> Result<(), String> {
    // One thread per CPU: every scene is independent, and there are many.
    let jobs: Vec<(Arch, &str)> = arches
        .iter()
        .flat_map(|&a| SCENES.iter().map(move |&name| (a, name)))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    while let Some(&(a, name)) =
                        jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        if let Err(e) = check_scene(a, name, bless) {
                            eprintln!("{e}");
                            failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                })
            })
            .collect();
        for w in workers {
            w.join().map_err(|_| String::from("a render panicked"))?;
        }
        match failed.load(std::sync::atomic::Ordering::Relaxed) {
            0 => Ok(()),
            n => Err(format!("{n} host renders differ from their goldens")),
        }
    })
}

fn check_scene(a: Arch, name: &str, bless: bool) -> Result<(), String> {
    let img = render(a, name)?;
    let out = crate::image::build_dir(a, name).join("host-render.png");
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&out, crate::png::encode(&img)).map_err(|e| e.to_string())?;
    // Blessed only from the machine that faulted (`test <arch> exception-…`).
    let exception = matches!(name, "exception-screen" | "exception-fault");
    Golden {
        path: crate::util::repo_root()
            .join("docs/golden")
            .join(a.name())
            .join(format!("{name}.png")),
        channel_tolerance: crate::GOLDEN_CHANNEL_TOLERANCE,
        max_diff_permille: crate::GOLDEN_MAX_DIFF_PERMILLE,
        bless: bless && !exception,
        masks: golden_masks(a, name),
    }
    .check(&img)
    .map_err(|e| format!("host render of {name} [{}]: {e}", a.name()))
}

fn exception_info<'a>(
    a: Arch,
    fault: bool,
    x86: &'a mut [scenes::Reg<'static>; 21],
    a64: &'a mut [scenes::Reg<'static>; 36],
) -> scenes::ExceptionInfo<'a> {
    match a {
        Arch::X86_64 => {
            let (kind, vector, gprs, addr) = if fault {
                (
                    scenes::EXCEPTION_FAULT_KIND_X86,
                    scenes::EXCEPTION_FAULT_VECTOR_X86,
                    scenes::EXCEPTION_FAULT_GPRS_X86,
                    scenes::EXCEPTION_FAULT_VA,
                )
            } else {
                (
                    scenes::EXCEPTION_TEST_KIND_X86,
                    scenes::EXCEPTION_TEST_VECTOR_X86,
                    scenes::EXCEPTION_TEST_GPRS_X86,
                    0,
                )
            };
            scenes::fill_x86_regs(gprs, addr, x86);
            scenes::ExceptionInfo {
                kind,
                vector,
                addr,
                pc: 0,
                regs: x86,
                pc_label: scenes::EXC_PC_X86,
                addr_label: scenes::EXC_ADDR_X86,
                esr: None,
                mask_iss: false,
            }
        }
        Arch::Aarch64 => {
            let (kind, vector, gprs, addr, esr, mask_iss) = if fault {
                (
                    scenes::EXCEPTION_FAULT_KIND_A64,
                    scenes::EXCEPTION_FAULT_VECTOR_A64,
                    scenes::EXCEPTION_FAULT_GPRS_A64,
                    scenes::EXCEPTION_FAULT_VA,
                    0, // ISS is masked; EC is drawn from this placeholder too, so
                    // fill a same-EL data abort with ISS 0 for the host (D40).
                    true,
                )
            } else {
                (
                    scenes::EXCEPTION_TEST_KIND_A64,
                    scenes::EXCEPTION_TEST_VECTOR_A64,
                    scenes::EXCEPTION_TEST_GPRS_A64,
                    0,
                    scenes::EXCEPTION_TEST_ESR_A64,
                    false,
                )
            };
            let esr = if fault {
                // EC 0x25 (DABT, same EL), IL = 1, ISS = 0. The ISS glyphs are masked.
                (0x25 << 26) | (1 << 25)
            } else {
                esr
            };
            scenes::fill_a64_regs(gprs, addr, esr, a64);
            scenes::ExceptionInfo {
                kind,
                vector,
                addr,
                pc: 0,
                regs: a64,
                pc_label: scenes::EXC_PC_A64,
                addr_label: scenes::EXC_ADDR_A64,
                esr: Some(esr),
                mask_iss,
            }
        }
    }
}

/// Load-dependent glyph rectangles for a QEMU capture of `name` (D40). Empty for
/// screens that must stay bit-identical between the host renderer and QEMU.
pub fn golden_masks(a: Arch, name: &str) -> Vec<crate::ppm::Mask> {
    if matches!(
        name,
        "desktop-empty"
            | "desktop-typed"
            | "desktop-typed-off"
            | "desktop-typed-space"
            | "desktop-moved"
            | "desktop-wallpaper"
            | "desktop-settings-app"
            | "desktop-welcome"
            | "desktop-welcome-done"
            | "desktop-wifi-list"
            | "desktop-wifi-joined"
            | "desktop-first-start"
            | "desktop-sign-in"
            | "desktop-sign-in-wrong"
            | "desktop-sign-in-forgot"
            | "desktop-sign-in-code"
            | "desktop-settings-walls"
            | "desktop-wallpaper-again"
            | "desktop-settings-changed"
            | "desktop-contrast"
            | "desktop-app"
            | "desktop-app-clicked"
            | "desktop-app-closed"
            | "desktop-app-reopened"
            | "desktop-app-ended"
            | "desktop-app-revived"
            | "desktop-overview"
            | "desktop-overview-chosen"
            | "desktop-images"
            | "desktop-terminal"
            | "desktop-nett"
            | "desktop-nett-start"
            | "desktop-nett-home"
            | "desktop-nett-list"
            | "desktop-nett-tabs"
            | "desktop-files"
            | "desktop-files-scrolled"
            | "desktop-files-reopened"
            | "desktop-files-refused"
            | "desktop-files-deleted"
            | "desktop-search"
    ) {
        let (w, h) = screen_size(a);
        return zelqa_desktop::clock::clock_areas(w as i32, h as i32)
            .iter()
            .map(|r| crate::ppm::Mask {
                x: r.x as u32,
                y: r.y as u32,
                w: r.w as u32,
                h: r.h as u32,
            })
            .collect();
    }
    if name != "exception-screen" && name != "exception-fault" {
        return Vec::new();
    }
    let fault = name == "exception-fault";
    let (w, h) = screen_size(a);
    let mut x86 = [scenes::Reg { name: "", value: 0 }; 21];
    let mut a64 = [scenes::Reg { name: "", value: 0 }; 36];
    let info = exception_info(a, fault, &mut x86, &mut a64);
    let screen = scenes::PanicScreen {
        appearance: Appearance::Dark,
        message: info.kind,
        location: "",
        serial: true,
        exception: Some(info),
    };
    let masks = scenes::exception_masks(w as i32, h as i32, &screen);
    let n = scenes::mask_count(&masks);
    masks[..n]
        .iter()
        .filter(|m| m.w > 0 && m.h > 0 && m.x >= 0 && m.y >= 0)
        .map(|m| crate::ppm::Mask {
            x: m.x as u32,
            y: m.y as u32,
            w: m.w as u32,
            h: m.h as u32,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Settings app as it is drawn, without the desktop around it, with `chosen`
    /// set first.
    fn settings_picture(light: bool, chosen: &[(u8, u32)]) -> Result<crate::ppm::Image, String> {
        use zelqa_window::setting;
        let mut desktop = zelqa_desktop::Desktop::new();
        desktop.set_viewport(1280, 800);
        desktop.host_app(zelqa_desktop::AppId::Settings);
        desktop.found_sound_card();
        // "Lyd" in the app's list of pages.
        desktop.set_app_setting(setting::PAGE, 12);
        for &(key, value) in chosen {
            desktop.set_app_setting(key, value);
        }
        let machine = StillMachine::default();
        machine.tell(&desktop);
        let package = include_bytes!("../../apps/innstillinger/innstillinger.zel");
        let mut app = zelqa_varde::App::load(package, "/home", Box::new(machine))
            .map_err(|_| "the app does not load".to_string())?;
        let (w, h) = (760u32, 520u32);
        app.resize(w as i32, h as i32, 1);
        app.start();
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w, h).ok_or("bad size")?;
        let look = if light {
            Appearance::Light
        } else {
            Appearance::Dark
        };
        let palette = look.palette();
        c.fill(palette.surface);
        app.draw(&mut c, palette);
        let rgb = px
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
            .collect();
        Ok(crate::ppm::Image {
            width: w as usize,
            height: h as usize,
            rgb,
        })
    }

    #[test]
    fn pages_of_settings_match_their_golden_pictures() {
        use zelqa_window::setting::{PAGE, VOLUME, WELCOME};
        let folder = crate::util::repo_root().join("docs/golden/host");
        for (name, light, chosen) in [
            ("sound-page-dark", false, &[(VOLUME, 64)][..]),
            ("sound-page-light", true, &[(VOLUME, 64)][..]),
            ("sound-page-silent", false, &[(VOLUME, 0)][..]),
            ("user-page-dark", false, &[(PAGE, 8)][..]),
            ("user-page-light", true, &[(PAGE, 8)][..]),
            ("welcome-1", false, &[(WELCOME, 1)][..]),
            ("welcome-2", false, &[(WELCOME, 2)][..]),
            ("welcome-3", false, &[(WELCOME, 3)][..]),
            ("welcome-4", false, &[(WELCOME, 4)][..]),
            ("welcome-5", false, &[(WELCOME, 5)][..]),
            ("welcome-6", false, &[(WELCOME, 6)][..]),
            ("welcome-7", false, &[(WELCOME, 7)][..]),
            ("welcome-8", false, &[(WELCOME, 8)][..]),
            ("welcome-9", false, &[(WELCOME, 9)][..]),
            ("welcome-10", false, &[(WELCOME, 10)][..]),
            ("welcome-2-light", true, &[(WELCOME, 2)][..]),
            ("welcome-4-light", true, &[(WELCOME, 4)][..]),
            ("welcome-8-light", true, &[(WELCOME, 8)][..]),
        ] {
            let drawn = crate::png::encode(&settings_picture(light, chosen).unwrap());
            let path = folder.join(format!("{name}.png"));
            if std::env::var_os("ZELQA_BLESS").is_some() {
                std::fs::create_dir_all(&folder).unwrap();
                std::fs::write(&path, &drawn).unwrap();
            }
            let golden = std::fs::read(&path).unwrap_or_default();
            assert!(golden == drawn, "{name} is not as its golden picture");
        }
    }

    #[test]
    fn the_report_of_the_desktop_has_what_the_app_in_a_window_shows() {
        // The calculator, with its answer brought over in the machine's messages.
        let mut desktop = zelqa_desktop::Desktop::new();
        desktop.set_viewport(1280, 800);
        desktop.host_app(zelqa_desktop::AppId::Calculator);
        let dock = desktop.dock_button_center(zelqa_desktop::AppId::Calculator);
        let mut calc = Calculator::open(desktop, dock).expect("opens");
        calc.desktop
            .ask_description(zelqa_desktop::AppId::Calculator);
        calc.hear().expect("answers");
        let report = calc.desktop.a11y();
        for button in ["7", "8", "+"] {
            let line = format!("element app=calculator role=knapp name=\"{button}\" state=\"\"");
            assert!(report.contains(&line), "{line} in {report:#?}");
        }
    }

    #[test]
    fn scenes_render_and_are_not_blank() {
        for a in crate::arch::ALL {
            for name in SCENES {
                let img = render(a, name).unwrap();
                crate::qemu::screen_content_check(&img).unwrap();
            }
        }
        assert!(render(Arch::X86_64, "nope").is_err());
    }
}
