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
    "desktop-app",
    "desktop-app-clicked",
    "desktop-app-closed",
    "desktop-app-reopened",
    "desktop-files",
    "desktop-control",
    "desktop-clock-before",
    "desktop-clock",
    "desktop-settings-light",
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
        writeln!(out, "pci: 4 device functions from MCFG/ECAM")?;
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
    zelqa_desktop::draw_pointer(c, x, y);
}

/// What `desktop-input` types in the editor.
fn type_words(desktop: &mut zelqa_desktop::Desktop) {
    for ch in "aø Æ@ll".chars() {
        desktop.handle(if ch == ' ' {
            zelqa_desktop::Key::Space
        } else {
            zelqa_desktop::Key::Char(ch)
        });
    }
}

/// An app of a scene: folders in memory, starting empty, and a clock that stands still.
#[derive(Default)]
struct StillMachine {
    folders: Vec<String>,
}

impl zelqa_varde::System for StillMachine {
    fn wall_ms(&self) -> i64 {
        0
    }
    fn monotonic_ns(&self) -> i64 {
        0
    }
    fn log(&mut self, _: &str) {}
    fn read(&mut self, _: &str) -> Result<Vec<u8>, zelqa_varde::Status> {
        Err(zelqa_varde::Status::NotFound)
    }
    fn write(&mut self, _: &str, _: &[u8]) -> Result<(), zelqa_varde::Status> {
        Err(zelqa_varde::Status::Io)
    }
    fn remove(&mut self, _: &str) -> Result<(), zelqa_varde::Status> {
        Err(zelqa_varde::Status::Io)
    }
    fn list(&mut self, path: &str) -> Result<Vec<zelqa_varde::Entry>, zelqa_varde::Status> {
        if path != "/home" && !self.folders.iter().any(|f| f == path) {
            return Err(zelqa_varde::Status::NotFound);
        }
        let below = |f: &String| {
            let name = f.strip_prefix(path)?.strip_prefix('/')?;
            (!name.contains('/')).then(|| name.to_string())
        };
        let entries = self.folders.iter().filter_map(below);
        Ok(entries
            .map(|name| zelqa_varde::Entry {
                name,
                folder: true,
                size: 0,
                changed: 0,
            })
            .collect())
    }
    fn make_folder(&mut self, path: &str) -> Result<(), zelqa_varde::Status> {
        if path == "/home" || self.folders.iter().any(|f| f == path) {
            return Err(zelqa_varde::Status::Denied);
        }
        self.folders.push(path.into());
        Ok(())
    }
    fn rename(&mut self, _: &str, _: &str) -> Result<(), zelqa_varde::Status> {
        Err(zelqa_varde::Status::Io)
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
        let package = include_bytes!("../../apps/kalkulator/kalkulator.tindrapp");
        Self::start(
            desktop,
            at,
            zelqa_desktop::AppId::Calculator,
            package,
            (320, 0),
        )
    }

    /// Opens `id` from the dock at `at`; a height of 0 is as high as its views are.
    fn start(
        mut desktop: zelqa_desktop::Desktop,
        at: (i32, i32),
        id: zelqa_desktop::AppId,
        package: &[u8],
        (width, high): (i32, i32),
    ) -> Result<Self, String> {
        desktop.handle_pointer(at.0, at.1);
        desktop.app_release(at);
        let mut app = zelqa_varde::App::load(package, "/home", Box::new(StillMachine::default()))?;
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
                AppEvent::Key { key, .. } => {
                    let key = match key {
                        Key::Char(c) => zelqa_varde::Key::Char(c),
                        Key::Enter => zelqa_varde::Key::Enter,
                        other => return Err(format!("the scene has no {other:?}")),
                    };
                    let mods = zelqa_varde::Mods::default();
                    self.app.input(zelqa_varde::Input::Key(key, mods));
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
        let palette = Appearance::Dark.palette();
        c.fill(palette.surface);
        self.app.draw(&mut c, palette);
        let taken = self.desktop.set_app_picture(self.id, w, h, &px);
        taken
            .then_some(())
            .ok_or_else(|| "the picture was not taken".into())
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
            text => self.app.button_centre(text).ok_or("no such button")?,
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
    Ok((again.desktop, dock))
}

/// A desktop, where its pointer is, and the places of a field and a button in it.
pub type FilesScene = (zelqa_desktop::Desktop, (i32, i32), [(i32, i32); 2]);

/// The file manager opened from the dock, a folder named `dok` typed and made. Returns the
/// desktop, where the pointer is and, for the runner, where the field and the button are.
pub fn files_desktop(w: i32, h: i32) -> Result<FilesScene, String> {
    use zelqa_desktop::{AppId, Desktop, Key};
    let mut desktop = Desktop::new();
    desktop.set_viewport(w, h);
    desktop.host_app(AppId::Files);
    let dock = desktop.dock_button_center(AppId::Files);
    let package = include_bytes!("../../apps/filer/filer.tindrapp");
    let mut files = Calculator::start(desktop, dock, AppId::Files, package, (560, 580))?;
    let click = |files: &mut Calculator, at: (i32, i32)| -> Result<(), String> {
        files.desktop.move_over_apps(at.0, at.1);
        files.desktop.handle_pointer(at.0, at.1);
        files.desktop.app_release(at);
        files.hear()?;
        files.settle();
        Ok(())
    };
    let field = files.button("")?;
    click(&mut files, field)?;
    for c in "dok".chars() {
        files.desktop.handle(Key::Char(c));
    }
    files.hear()?;
    let make = files.button("Ny mappe")?;
    click(&mut files, make)?;
    files.picture()?;
    Ok((files.desktop, make, [field, make]))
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
            let mut desktop = zelqa_desktop::Desktop::new();
            desktop.set_viewport(c.width(), c.height());
            let (mut x, mut y) = desktop.dock_button_center(zelqa_desktop::AppId::Editor);
            desktop.handle_pointer(x, y);
            type_words(&mut desktop);
            if name == "desktop-typed-off" {
                zelqa_desktop::look::wallpaper(&mut c, desktop.wallpaper());
                desktop.render_without_caret(&mut c);
            } else {
                if name != "desktop-typed" {
                    desktop.handle(zelqa_desktop::Key::Space);
                }
                if name == "desktop-moved" {
                    let to = move_window(&mut desktop)?;
                    (x, y) = (to.0, to.1 + 7);
                }
                desktop.render(&mut c);
            }
            pointed_at(&mut c, &desktop, (x, y));
        }
        // Where `desktop-input` goes next: Settings opened from the dock and one
        // click on the background row.
        "desktop-wallpaper" => {
            let mut desktop = zelqa_desktop::Desktop::new();
            desktop.set_viewport(c.width(), c.height());
            let (x, y) = desktop.dock_button_center(zelqa_desktop::AppId::Editor);
            desktop.handle_pointer(x, y);
            type_words(&mut desktop);
            desktop.handle(zelqa_desktop::Key::Space);
            move_window(&mut desktop)?;
            let (x, y) = desktop.dock_button_center(zelqa_desktop::AppId::Settings);
            desktop.handle_pointer(x, y);
            let (x, y) = desktop
                .settings_row_center(zelqa_desktop::settings::Row::Wallpaper)
                .ok_or("Settings did not open")?;
            desktop.handle_pointer(x, y);
            desktop.render(&mut c);
            pointed_at(&mut c, &desktop, (x, y));
        }
        // A Varde app in its own process, after a sum has been typed in it; then the
        // desktop after its close button.
        "desktop-app" | "desktop-app-clicked" | "desktop-app-closed" | "desktop-app-reopened" => {
            let step = match name {
                "desktop-app" => AppStep::Typed,
                "desktop-app-clicked" => AppStep::Clicked,
                "desktop-app-closed" => AppStep::Closed,
                _ => AppStep::Reopened,
            };
            let (desktop, at) = calculator_desktop(c.width(), c.height(), step)?;
            desktop.render(&mut c);
            pointed_at(&mut c, &desktop, at);
        }
        "desktop-files" => {
            let (desktop, at, _) = files_desktop(c.width(), c.height())?;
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
            | "desktop-app"
            | "desktop-app-clicked"
            | "desktop-app-closed"
            | "desktop-app-reopened"
            | "desktop-files"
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
