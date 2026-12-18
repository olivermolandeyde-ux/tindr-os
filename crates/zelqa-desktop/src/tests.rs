// SPDX-License-Identifier: Apache-2.0
//! Host tests for the desktop window manager, shell, apps, scripts and fuzzing.

use super::*;

#[test]
fn windows_focus_tiling_maximize_minimize_close_and_workspaces() {
    let mut d = Desktop::new();
    assert_eq!(d.workspace().windows.len(), 0);
    d.open_app(AppId::Files);
    d.open_app(AppId::Terminal);
    d.open_app(AppId::Editor);
    assert_eq!(d.workspace().windows.len(), 3);
    assert_eq!(d.workspace().active, Some(3));
    // Opening an existing app focuses it instead of duplicating it.
    d.open_app(AppId::Files);
    assert_eq!(d.workspace().windows.len(), 3);
    assert_eq!(d.workspace().windows.last().unwrap().app, AppId::Files);
    assert_eq!(d.workspace().active, Some(1));
    // Cycle forward and backward.
    assert!(d.cycle_focus(1));
    assert_eq!(d.workspace().active, Some(2));
    assert!(d.cycle_focus(-1));
    assert_eq!(d.workspace().active, Some(1));
    // Tiling, maximize, minimize.
    d.toggle_tiling();
    assert_eq!(d.workspace().layout, LayoutMode::Tiling);
    d.toggle_maximize_active();
    assert!(
        d.workspace()
            .windows
            .iter()
            .find(|w| w.id == 1)
            .unwrap()
            .maximized
    );
    d.toggle_minimize_active();
    assert!(
        d.workspace()
            .windows
            .iter()
            .find(|w| w.id == 1)
            .unwrap()
            .minimized
    );
    assert_ne!(d.workspace().active, Some(1));
    // Close active removes it and selects another window.
    let active = d.workspace().active;
    d.close_active();
    assert!(!d.workspace().windows.iter().any(|w| Some(w.id) == active));
    assert_eq!(d.workspace().windows.len(), 2);
    // Workspaces.
    d.new_workspace();
    assert_eq!(d.workspaces.len(), 2);
    assert_eq!(d.current, 1);
    assert_eq!(d.workspace().name, "Arbeid 2");
    assert!(d.workspace().windows.is_empty());
    d.open_app(AppId::Calculator);
    assert_eq!(d.workspace().windows.len(), 1);
    assert!(d.switch_workspace(0));
    assert_eq!(d.workspace().windows.len(), 2);
    assert!(!d.switch_workspace(9));
    // Tab and Backtab are global window cycling.
    let before = d.workspace().active;
    assert!(d.handle(Key::Tab));
    assert_ne!(d.workspace().active, before);
    assert!(d.handle(Key::Backtab));
    assert_eq!(d.workspace().active, before);
}

#[test]
fn command_palette_filters_selects_and_runs() {
    let mut d = Desktop::new();
    d.toggle_palette();
    assert!(d.palette_open);
    assert_eq!(d.palette_matches().len(), AppId::ALL.len());
    for ch in "kal".chars() {
        assert!(d.handle(Key::Char(ch)));
    }
    assert_eq!(d.palette_matches(), alloc::vec![AppId::Calculator]);
    let _ = d.handle(Key::Enter);
    assert!(!d.palette_open);
    assert_eq!(d.workspace().active, Some(1));
    assert_eq!(d.workspace().windows[0].app, AppId::Calculator);
    assert_eq!(d.notifications.len(), 1);
    // Arrow selection and Escape.
    d.toggle_palette();
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Escape);
    assert!(!d.palette_open);
    // A query with no matches does nothing on Enter.
    d.toggle_palette();
    for ch in "zzz".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    assert!(d.palette_matches().is_empty());
    let _ = d.handle(Key::Enter);
    assert!(d.palette_open);
    let _ = d.handle(Key::Escape);
}

#[test]
fn notifications_and_settings_gate_notifications_and_theme() {
    let mut d = Desktop::new();
    d.notify("Tittel", "Kropp");
    assert_eq!(d.notifications.len(), 1);
    for i in 0..10 {
        d.notify("N", &format!("{i}"));
    }
    assert!(d.notifications.len() <= 4);
    d.dismiss_notifications();
    assert!(d.notifications.is_empty());
    let mut d = Desktop::new();
    d.open_app(AppId::Settings);
    assert_eq!(d.theme, Theme::Dark);
    let _ = d.handle(Key::Enter);
    assert_eq!(d.theme, Theme::Light);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Enter);
    assert!(!d.animations);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Enter);
    assert!(!d.notifications_enabled);
    d.notify("Ignored", "body");
    assert!(d.notifications.is_empty());
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Up);
    assert_eq!(d.settings_index, 0);
}

#[test]
fn each_app_handles_keyboard_scripts_and_a11y() {
    let report = script_report();
    assert_eq!(report.len(), 15);
    assert_eq!(report, script_report());
    let joined = report.join("\n");
    assert!(joined.contains("files app app=files selected=1 count=6 name=\"Bilder\""));
    assert!(joined.contains("files notifications=1"));
    assert!(joined.contains("terminal app app=terminal lines=0"));
    assert!(joined.contains("editor app app=editor chars=9 text=\"Hei\\nZelqa\""));
    assert!(joined.contains("images app app=images index=1 of=3 name=\"Fjell\""));
    assert!(joined.contains("monitor app app=monitor tick=3 paused=true"));
    assert!(joined.contains("calculator add app app=calculator expr=\"12+30\" result=42"));
    assert!(joined.contains("calculator mul app app=calculator expr=\"7*6\" result=42"));
    assert!(joined.contains("calculator clear app app=calculator expr=\"\" result=0"));
    assert!(joined.contains("settings app app=settings index=2 row=\"Varsler\""));
    assert!(joined.contains("settings muted_notifications=0"));
    assert!(joined.contains("wm "));
    assert!(joined.contains("windows=2"));
    assert!(joined.contains("palette "));
    assert!(joined.contains("palette notifications=1 title=Kommandopalett"));

    // Individual controls also work outside the script report.
    let mut d = Desktop::new();
    d.open_app(AppId::Editor);
    for ch in "aæ".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Backspace);
    assert_eq!(d.editor_text, "a");
    d.open_app(AppId::Images);
    assert_eq!(d.image_index, 0);
    let _ = d.handle(Key::Left);
    assert_eq!(d.image_index, 2);
    d.open_app(AppId::Calculator);
    let _ = d.handle(Key::Char('x'));
    assert_eq!(d.calc_expr, "");
    let _ = d.handle(Key::Char('7'));
    let _ = d.handle(Key::Char('-'));
    let _ = d.handle(Key::Char('2'));
    let _ = d.handle(Key::Enter);
    assert_eq!(d.calc_result, 5);
    // Terminal supports backspace and echo.
    let mut d = Desktop::new();
    d.open_app(AppId::Terminal);
    for ch in "ekko hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Backspace);
    let _ = d.handle(Key::Char('!'));
    let _ = d.handle(Key::Enter);
    assert!(d.term_lines.iter().any(|l| l == "he!"));
}

#[test]
fn demo_desktop_a11y_and_render_are_deterministic() {
    let a = desktop_a11y();
    let b = desktop_a11y();
    assert_eq!(a, b);
    assert!(a[0].starts_with(
        "desktop theme=dark workspace=Hoved of=1 layout=tiling active=calculator palette=false"
    ));
    assert!(a.iter().any(|l| l.starts_with("panel brand=\"ZELQA\"")));
    assert!(
        a.iter()
            .any(|l| l.contains("app=files title=\"Filer\"") && l.contains("focused=false"))
    );
    assert!(
        a.iter()
            .any(|l| l.contains("app=terminal title=\"Terminal\""))
    );
    assert!(
        a.iter().any(
            |l| l.contains("app=calculator title=\"Kalkulator\"") && l.contains("focused=true")
        )
    );
    assert!(
        a.iter()
            .any(|l| l.starts_with("notification title=\"Velkommen til ZELQA\""))
    );
    assert!(
        a.last()
            .unwrap()
            .contains("app=calculator expr=\"12+30\" result=42")
    );

    let (w, h) = (1024, 768);
    let mut first = std::vec![0u32; w * h];
    let mut second = std::vec![0u32; w * h];
    {
        let mut c = Canvas::new(&mut first, w as u32, h as u32).unwrap();
        desktop_scene(&mut c);
    }
    {
        let mut c = Canvas::new(&mut second, w as u32, h as u32).unwrap();
        desktop_scene(&mut c);
    }
    assert_eq!(first, second);
    assert!(first.iter().filter(|&&p| p != first[0]).count() > 10_000);
    // Floating mode also draws without panics on both sizes.
    let mut floating = Desktop::new();
    floating.theme = Theme::Light;
    floating.open_app(AppId::Files);
    floating.open_app(AppId::Settings);
    let (w2, h2) = (1280, 800);
    let mut buf = std::vec![0u32; w2 * h2];
    let mut c = Canvas::new(&mut buf, w2 as u32, h2 as u32).unwrap();
    floating.render(&mut c);
    assert!(buf.iter().any(|&p| p != buf[0]));
}

#[test]
fn fuzzed_keys_never_panic_and_keep_desktop_invariants() {
    let mut d = Desktop::new();
    let mut seed = 0x9e37_79b9u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let keys = [
        Key::Tab,
        Key::Backtab,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Enter,
        Key::Space,
        Key::Escape,
        Key::Char('7'),
        Key::Char('a'),
        Key::Char('æ'),
        Key::Backspace,
    ];
    for _ in 0..4000 {
        match rnd() % 17 {
            0 => d.open_app(AppId::ALL[(rnd() as usize) % AppId::ALL.len()]),
            1 => d.toggle_palette(),
            2 => d.toggle_tiling(),
            3 => d.toggle_maximize_active(),
            4 => d.toggle_minimize_active(),
            5 => d.new_workspace(),
            6 => {
                let i = (rnd() as usize) % (d.workspaces.len() + 1);
                let _ = d.switch_workspace(i);
            }
            7 => d.close_active(),
            8 => {
                let _ = d.cycle_focus(if rnd() % 2 == 0 { 1 } else { -1 });
            }
            _ => {
                let _ = d.handle(keys[(rnd() as usize) % keys.len()]);
            }
        }
        assert!(!d.workspaces.is_empty());
        assert!(d.current < d.workspaces.len());
        let ws = d.workspace();
        let mut ids: alloc::vec::Vec<u32> = ws.windows.iter().map(|w| w.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ws.windows.len());
        assert!(ws.active.is_none() || ws.windows.iter().any(|w| Some(w.id) == ws.active));
        assert!(d.files_selected < FILES.len());
        assert!(d.image_index < IMAGE_NAMES.len());
        assert!(d.notifications.len() <= 4);
        assert!(d.settings_index < SETTINGS_ROWS.len());
    }
}
