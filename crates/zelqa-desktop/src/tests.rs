// SPDX-License-Identifier: Apache-2.0
//! Host tests for the desktop window manager, pointer/keyboard routes, shell,
//! real app data, scripts and fuzzing.

use super::*;

use crate::hosted::AppEvent;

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
fn pointer_reaches_panel_dock_window_controls_workspaces_and_search() {
    let mut d = Desktop::new();
    // The switch toggles tiling, the magnifier opens the search field.
    assert!(d.click_tool(Tool::Tiling));
    assert_eq!(d.workspace().layout, LayoutMode::Tiling);
    assert!(d.click_tool(Tool::Search));
    assert!(d.search_open);
    // Clicking an empty spot outside it closes it.
    assert!(d.handle_pointer(6, 6));
    assert!(!d.search_open);

    // Dock clicks open apps as real windows.
    for app in [AppId::Files, AppId::Terminal, AppId::Editor] {
        let (x, y) = d.dock_button_center(app);
        assert!(d.handle_pointer(x, y));
    }
    assert_eq!(d.workspace().windows.len(), 3);
    assert_eq!(d.workspace().active, Some(3));

    // Title-bar controls: maximize, minimize, close (slots 1, 0, 2).
    let (mx, my) = d.window_control_center(3, 1).unwrap();
    assert!(d.handle_pointer(mx, my));
    assert!(
        d.workspace()
            .windows
            .iter()
            .find(|w| w.id == 3)
            .unwrap()
            .maximized
    );
    let (nx, ny) = d.window_control_center(3, 0).unwrap();
    assert!(d.handle_pointer(nx, ny));
    assert!(
        d.workspace()
            .windows
            .iter()
            .find(|w| w.id == 3)
            .unwrap()
            .minimized
    );
    assert_eq!(d.workspace().active, Some(2));
    let (cx, cy) = d.window_control_center(2, 2).unwrap();
    assert!(d.handle_pointer(cx, cy));
    assert!(!d.workspace().windows.iter().any(|w| w.id == 2));
    assert_eq!(d.workspace().active, Some(1));

    // New-workspace button and workspace tabs.
    let (wx, wy) = d.new_workspace_button_center();
    assert!(d.handle_pointer(wx, wy));
    assert_eq!(d.workspaces.len(), 2);
    assert_eq!(d.current, 1);
    let (cx, cy) = d.dock_button_center(AppId::Calculator);
    assert!(d.handle_pointer(cx, cy));
    assert_eq!(d.workspace().windows.len(), 1);
    let (sx, sy) = d.workspace_button_center(0).unwrap();
    assert!(d.handle_pointer(sx, sy));
    assert_eq!(d.current, 0);
    assert_eq!(d.workspace().windows.len(), 2);
    assert!(d.workspace_button_center(9).is_none());

    // Clicking a window focuses and raises it; dock click restores minimized.
    let (tx, ty) = d.dock_button_center(AppId::Terminal);
    assert!(d.handle_pointer(tx, ty));
    assert_eq!(d.workspace().windows.last().unwrap().app, AppId::Terminal);
    let (fx, fy) = d.dock_button_center(AppId::Files);
    assert!(d.handle_pointer(fx, fy));
    assert_eq!(d.workspace().active, Some(1));
    let (ix, iy) = d.dock_button_center(AppId::Images);
    assert!(d.handle_pointer(ix, iy));
    assert_eq!(d.workspace().windows.last().unwrap().app, AppId::Images);
    let active = d.workspace().active.unwrap();
    assert_eq!(
        d.workspace()
            .windows
            .iter()
            .find(|w| w.id == active)
            .unwrap()
            .app,
        AppId::Images
    );

    // The apps under the search field are clickable as well.
    let mut p = Desktop::new();
    assert!(p.click_tool(Tool::Search));
    let (rx, ry) = p.search_app_center(5).unwrap();
    assert!(p.handle_pointer(rx, ry));
    assert!(!p.search_open);
    assert_eq!(p.workspace().active, Some(1));
    assert_eq!(p.workspace().windows[0].app, AppId::Calculator);
}

/// The control center is icons with names a screen reader gets, works from the
/// keyboard, stays open for switches and closes for everything else.
#[test]
fn control_center_switches_opens_tools_and_closes() {
    let mut d = Desktop::new();
    let (x, y) = d.control_button_center();
    assert!(d.control_item_center(0).is_none());
    assert!(d.handle_pointer(x, y));
    let lines = d.a11y();
    for line in [
        "control open=true focus=- items=20",
        "control-switch index=0 name=\"Mørkt tema\" on=true",
        "control-switch index=3 name=\"Side om side\" on=false",
        "control-button index=19 name=\"Innstillinger\"",
    ] {
        assert!(lines.iter().any(|l| l == line), "missing {line}");
    }
    // Two switches in a row without reopening the panel; undo takes one back.
    for index in [0, 3] {
        let (x, y) = d.control_item_center(index).unwrap();
        assert!(d.handle_pointer(x, y));
        assert!(d.control_open);
    }
    assert_eq!(d.theme, Theme::Light);
    assert_eq!(d.workspace().layout, LayoutMode::Tiling);
    assert!(d.undo());
    assert_eq!(d.theme, Theme::Dark);
    // Between the items nothing happens; outside, the panel closes.
    let panel = control::panel_rect(d.viewport_w, 1);
    assert!(d.handle_pointer(panel.x + 2, panel.y + 2));
    assert!(d.control_open);
    assert!(d.handle_pointer(panel.x - 5, panel.y + 40));
    assert!(!d.control_open);
    assert!(d.workspace().windows.is_empty());
    // Keyboard: the last item is Settings; down goes from row to row.
    d.toggle_control();
    assert!(d.handle(Key::Right));
    assert!(d.handle(Key::Down));
    assert_eq!(d.control_focus, Some(4));
    assert!(d.handle(Key::Down));
    // The second line of pictures, then the buttons.
    assert_eq!(d.control_focus, Some(10));
    assert!(d.handle(Key::Down));
    assert!(d.control_focus.is_some_and(|i| i >= 16));
    assert!(d.handle(Key::Up));
    assert!(d.handle(Key::Up));
    assert!(d.handle(Key::Up));
    assert_eq!(d.control_focus, Some(0));
    assert!(d.handle(Key::Left));
    assert!(d.handle(Key::Enter));
    assert!(!d.control_open);
    assert_eq!(d.workspace().windows[0].app, AppId::Settings);
    // Every tool is still reachable by clicking.
    for (tool, open) in [
        (Tool::Search, (|d| d.search_open) as fn(&Desktop) -> bool),
        (Tool::Clipboard, |d| d.clipboard_open),
        (Tool::History, |d| d.history_open),
        (Tool::TimeTravel, |d| d.timetravel_open),
        (Tool::Session, |d| d.session_open),
        (Tool::Access, |d| d.access_open),
        (Tool::Backup, |d| d.backup_open),
    ] {
        assert!(d.click_tool(tool), "{tool:?}");
        assert!(open(&d), "{tool:?} did not open");
        assert!(d.handle(Key::Escape));
        assert!(!open(&d), "{tool:?} did not close");
    }
}

/// Nothing in the control center touches or leaves the panel, at any screen size.
#[test]
fn control_center_items_fit_their_panel() {
    for (w, k) in [(800, 1), (1024, 1), (2560, 2)] {
        let panel = control::panel_rect(w, k);
        assert!(panel.x >= 0 && panel.x + panel.w <= w);
        let rects: Vec<Rect> = (0..control::ITEMS)
            .map(|i| control::item_rect(i, w, k))
            .chain((0..4).map(|i| control::name_rect(i, w, k)))
            .collect();
        for (i, r) in rects.iter().enumerate() {
            assert!(r.x >= panel.x && r.x + r.w <= panel.x + panel.w, "{i}");
            assert!(r.y >= panel.y && r.y + r.h <= panel.y + panel.h, "{i}");
            for (j, o) in rects.iter().enumerate().skip(i + 1) {
                // Side by side, eight pixels at least: names must not read as one.
                let apart = r.x + r.w + 8 * k <= o.x
                    || o.x + o.w + 8 * k <= r.x
                    || r.y + r.h <= o.y
                    || o.y + o.h <= r.y;
                assert!(apart, "{i} touches {j}");
            }
        }
    }
}

#[test]
fn search_field_filters_selects_and_runs_apps() {
    let mut d = Desktop::new();
    assert!(d.click_tool(Tool::Search));
    assert!(d.search_open);
    let shown = (0..).map_while(|i| d.search_app_center(i)).count();
    assert_eq!(shown, AppId::ALL.len());
    for ch in "kal".chars() {
        assert!(d.handle(Key::Char(ch)));
    }
    assert_eq!(d.finder_results(), [finder::Found::App(AppId::Calculator)]);
    let _ = d.handle(Key::Enter);
    assert!(!d.search_open);
    assert_eq!(d.workspace().active, Some(1));
    assert_eq!(d.workspace().windows[0].app, AppId::Calculator);
    // Arrow selection and Escape.
    assert!(d.click_tool(Tool::Search));
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Escape);
    assert!(!d.search_open);
    // The arrows and Enter also work without typing anything.
    assert!(d.click_tool(Tool::Search));
    assert!(d.handle(Key::Enter));
    assert!(d.search_open, "nothing is chosen yet");
    assert!(d.handle(Key::Right));
    assert!(d.handle(Key::Right));
    assert!(d.handle(Key::Enter));
    assert!(!d.search_open);
    assert_eq!(d.workspace().windows.last().unwrap().app, AppId::ALL[1]);
    // A query with no matches does nothing on Enter.
    assert!(d.click_tool(Tool::Search));
    for ch in "zzz".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    assert!(d.finder_results().is_empty());
    let _ = d.handle(Key::Enter);
    assert!(d.search_open);
    let _ = d.handle(Key::Escape);
}

#[test]
fn terminal_commands_and_history_are_real() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Terminal);
    let run = |d: &mut Desktop, text: &str| {
        for ch in text.chars() {
            let _ = d.handle(Key::Char(ch));
        }
        let _ = d.handle(Key::Enter);
    };
    run(&mut d, "hjelp");
    assert!(d.term_lines[0] == "zelqa> hjelp");
    assert_eq!(
        d.term_lines[1],
        "kommandoer: hjelp, ls, klar, ekko <tekst>, tid"
    );
    run(&mut d, "ls");
    assert!(
        d.term_lines
            .iter()
            .any(|l| l == "Dokumenter  Bilder  Prosjekter")
    );
    assert!(
        d.term_lines
            .iter()
            .any(|l| l == "notater.txt  budsjett.csv  logo.png")
    );
    run(&mut d, "ekko hei med deg");
    assert!(d.term_lines.iter().any(|l| l == "hei med deg"));
    // The real time, or that there is none.
    run(&mut d, "tid");
    assert_eq!(d.term_lines.last().unwrap(), "maskinen har ingen klokke");
    d.set_wall_seconds(1_794_701_565);
    run(&mut d, "tid");
    assert_eq!(d.term_lines.last().unwrap(), "00:12  Søndag 15. november");
    run(&mut d, "ukjent");
    assert!(d.term_lines.iter().any(|l| l == "ukjent kommando: ukjent"));
    // History recalls previous commands with Up/Down.
    assert_eq!(d.term_history.len(), 5);
    assert!(d.handle(Key::Up));
    assert_eq!(d.term_input, "ukjent");
    assert!(d.handle(Key::Up));
    assert_eq!(d.term_input, "tid");
    assert!(d.handle(Key::Down));
    assert_eq!(d.term_input, "ukjent");
    assert!(d.handle(Key::Down));
    assert_eq!(d.term_input, "");
    assert!(!d.handle(Key::Down));
    // Clear empties the screen but keeps history for recall.
    run(&mut d, "klar");
    assert!(d.term_lines.is_empty());
    assert!(d.handle(Key::Up));
    assert_eq!(d.term_input, "klar");
    // Backspace and echo still work.
    let mut e = Desktop::new();
    open_via_dock(&mut e, AppId::Terminal);
    for ch in "ekko hei".chars() {
        let _ = e.handle(Key::Char(ch));
    }
    let _ = e.handle(Key::Backspace);
    let _ = e.handle(Key::Char('!'));
    let _ = e.handle(Key::Enter);
    assert!(e.term_lines.iter().any(|l| l == "he!"));
}

#[test]
fn images_are_three_real_decoded_pngs() {
    let mut digests = alloc::vec::Vec::new();
    let mut image_data = alloc::vec::Vec::new();
    for i in 0..3 {
        let decoded = decode_image(i).expect("fixture PNG decodes");
        assert_eq!((decoded.width(), decoded.height()), (64, 40));
        let pixels = decoded.pixels();
        assert_eq!(pixels.len(), 64 * 40);
        let mut colors = alloc::vec::Vec::new();
        for px in pixels {
            colors.push(px.to_rgb24());
        }
        colors.sort_unstable();
        colors.dedup();
        assert!(colors.len() > 12, "image {i} has real varied pixels");
        assert!(pixels.iter().all(|p| p.a == 255));
        image_data.push(colors);
        let mut d = Desktop::new();
        open_via_dock(&mut d, AppId::Images);
        d.image_index = i;
        digests.push(d.frame_digest());
    }
    assert_ne!(image_data[0], image_data[1]);
    assert_ne!(image_data[1], image_data[2]);
    assert_ne!(image_data[0], image_data[2]);
    assert_ne!(digests[0], digests[1]);
    assert_ne!(digests[1], digests[2]);
    assert_ne!(digests[0], digests[2]);
}

#[test]
fn monitor_uses_real_samples_and_pause_freezes_values() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Monitor);
    let start = d.a11y().last().cloned().unwrap();
    assert!(start.contains("samples=0 paused=false cpu=- ram=- total=-"));
    assert!(d.frame_digest() != 0);
    assert!(d.submit_system_stats(SystemStats::new(37, 512, 2048)));
    assert!(d.submit_system_stats(SystemStats::new(41, 520, 2048)));
    let live = d.a11y().last().cloned().unwrap();
    assert!(live.contains("samples=2 paused=false cpu=41% ram=520MB total=2048MB"));
    assert!(d.handle(Key::Space));
    let paused_digest = d.frame_digest();
    assert!(!d.submit_system_stats(SystemStats::new(99, 999, 2048)));
    let paused = d.a11y().last().cloned().unwrap();
    assert!(paused.contains("samples=2 paused=true cpu=41% ram=520MB total=2048MB"));
    assert_eq!(d.frame_digest(), paused_digest);
    assert!(d.handle(Key::Space));
    assert!(d.submit_system_stats(SystemStats::new(150, 4096, 2048)));
    let resumed = d.a11y().last().cloned().unwrap();
    assert!(resumed.contains("samples=3 paused=false cpu=100% ram=2048MB total=2048MB"));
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
    open_via_dock(&mut d, AppId::Settings);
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
fn script_report_uses_real_input_and_has_per_app_frames() {
    let report = script_report();
    assert_eq!(report.len(), 117); // eight apps more under "Tilganger"
    assert_eq!(report, script_report());
    let joined = report.join("\n");
    assert!(joined.contains("browser start page=hjem url=zelqa://hjem status=\"Klar\""));
    assert!(joined.contains("browser link page=artikkel url=zelqa://artikkel"));
    assert!(joined.contains("browser back page=hjem"));
    assert!(joined.contains("browser forward page=artikkel"));
    assert!(joined.contains(
        "browser missing ok=false page=artikkel status=\"Fant ikke siden: finnes-ikke\""
    ));
    assert!(joined.contains("browser focus name=navn"));
    assert!(joined.contains("browser typed value=\"Åse\""));
    assert!(joined.contains("browser checkbox checked=true"));
    assert!(joined.contains("browser submit text=\"Takk, Åse! Du får nyheter.\""));
    assert!(joined.contains("browser counter text=\"Talt 2 ganger\""));
    assert!(joined.contains("browser-text id=\"tall\" text=\"Talt 2 ganger\""));
    assert!(joined.contains("browser-home frame="));
    assert!(joined.contains("files app app=files selected=0 count=3 name=\"Fjord.png\""));
    assert!(joined.contains("files notifications=0"));
    assert!(joined.contains(
        "terminal app app=terminal lines=11 input=\"\" last=\"ukjent kommando: ukjent\""
    ));
    assert!(joined.contains("terminal history=\"ukjent\""));
    assert!(joined.contains("editor app app=editor chars=9 text=\"Hei\\nZelqa\""));
    assert!(joined.contains("images app app=images index=1 of=3 name=\"Fjell\""));
    assert!(
        joined.contains(
            "monitor app app=monitor samples=2 paused=true cpu=41% ram=520MB total=2048MB"
        )
    );
    assert!(joined.contains("monitor paused_rejected=true"));
    assert!(joined.contains("calculator add app app=calculator expr=\"12+30\" result=42"));
    assert!(joined.contains("calculator mul app app=calculator expr=\"7*6\" result=42"));
    assert!(joined.contains("calculator clear app app=calculator expr=\"\" result=0"));
    assert!(joined.contains("settings app app=settings index=2 row=\"Varsler\""));
    assert!(joined.contains("settings muted_notifications=0"));
    assert!(joined.contains(
        "wm desktop theme=dark workspace=Hoved of=2 layout=tiling active=files notifications=0 windows=2"
    ));
    assert!(joined.contains("wm workspace2 name=Arbeid 2 current=0"));
    assert!(joined.contains(
        "palette desktop theme=dark workspace=Hoved of=1 layout=floating active=calculator notifications=0"
    ));
    assert!(joined.contains("palette notifications=0 title="));
    assert!(joined.contains("search search query=\"fj\" selected=0 matches=2 shown=2"));
    assert!(joined.contains("search search-item index=0 path=\"/Bilder/Fjell.png\" rank=prefix"));
    assert!(joined.contains("search search-item index=1 path=\"/Bilder/Fjord.png\" rank=prefix"));
    assert!(joined.contains("search opened=/Bilder/Fjord.png app=images image=Fjord"));
    assert!(joined.contains("search exact opened=/Bilder/Skog.png app=images image=Skog"));
    assert!(joined.contains("search empty enter_open=true open=false"));
    assert!(joined.contains(
        "search folder app app=files selected=0 count=6 name=\"Dokumenter\" kind=\"mappe\" opened=/Dokumenter"
    ));
    let hei_sum = zelqa_experience::checksum(b"Hei");
    assert!(joined.contains(&format!(
        "timetravel timetravel file=\"/notater.txt\" selected=3 revisions=4 current_size=3 current_checksum={hei_sum:016x}"
    )));
    assert!(joined.contains("timetravel timetravel-revision index=0 time=1000 size=15 checksum="));
    assert!(joined.contains("label=\"lagret\""));
    assert!(joined.contains(
        "timetravel restored app app=editor chars=28 text=\"Andre utkast\\nblåbærsyltetøy\\n\""
    ));
    assert!(joined.contains("timetravel after timetravel-revision index=4 time=5000 size=31"));
    assert!(joined.contains("label=\"rollback\""));
    assert!(joined.contains("history open=true undo=5 redo=0 focus=undo last=\"settings\""));
    assert!(joined.contains("history-button action=undo enabled=true"));
    assert!(joined.contains("history-button action=redo enabled=false"));
    assert!(joined.contains("history undo undo=4 redo=1 theme=dark settings=0 editor=ab"));
    assert!(joined.contains("history undo2 undo=3 redo=2 files=1"));
    assert!(joined.contains("history redo undo=4 redo=1 files=2"));
    assert!(joined.contains("clipboard open=true selected=0 entries=1 pinned=0"));
    assert!(joined.contains("clipboard-entry index=0 pinned=false text=\"blåbær\""));
    assert!(joined.contains("clipboard-button action=clear enabled=true"));
    assert!(joined.contains("clipboard open=true selected=0 entries=1 pinned=1"));
    assert!(joined.contains("clipboard-entry index=0 pinned=true text=\"blåbær\""));
    assert!(joined.contains("clipboard-button action=clear enabled=false"));
    assert!(joined.contains("clipboard pasted input=\"ekko blåbær\" last=\"blåbær\""));
    assert!(joined.contains(
        "session open=true saved=true workspaces=2 current=0 apps=3 active=settings clipboard=1 undo=5"
    ));
    assert!(joined.contains("session-button action=save enabled=true"));
    assert!(joined.contains("session-button action=restore enabled=true"));
    assert!(joined.contains(
        "session restored desktop theme=dark workspace=Hoved of=2 layout=floating active=settings notifications=0"
    ));
    assert!(joined.contains("session app app app=settings index=7 row=\"Økt\" theme=dark"));
    assert!(joined.contains("session clipboard entries=1 current=\"notat\" undo_depth=5"));
    assert!(joined.contains("access open=true apps=11 selected=2"));
    assert!(joined.contains(
        "access-app index=8 app zelqa.limited: declared=perm.file.read = /notes/public.txt,perm.file.write = /notes/out.txt granted=perm.file.read = /notes/public.txt,perm.file.write = /notes/out.txt denied=- extra=-"
    ));
    assert!(joined.contains(
        "access-app index=9 app zelqa.trusted: declared=perm.device = 1af4:1001,perm.file.write = /system/config,perm.net = tcp,perm.net = udp,perm.registry = echo granted=perm.device = 1af4:1001,perm.net = tcp,perm.net = udp,perm.registry = echo denied=perm.file.write = /system/config extra=-"
    ));
    assert!(
        joined.contains(
            "access-app index=10 app zelqa.spinner: declared=- granted=- denied=- extra=-"
        )
    );
    assert!(joined.contains("backup open=true saved=true files=2 status=\"verifisert\""));
    assert!(
        joined.contains("backup mismatch backup open=true saved=true files=2 status=\"avvik\"")
    );
    assert!(joined.contains("backup restored app app=editor"));
    assert!(joined.contains("backup note=\"Hei\""));
    assert!(
        joined
            .contains("backup verified backup open=true saved=true files=2 status=\"verifisert\"")
    );
    for name in [
        "files",
        "terminal",
        "editor",
        "images",
        "monitor",
        "calculator",
        "settings",
        "wm",
        "palette",
        "search",
        "search-folder",
        "timetravel",
        "history",
        "clipboard",
        "session",
        "access",
        "backup",
    ] {
        let prefix = format!("{name} frame=");
        let line = report
            .iter()
            .find(|l| l.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing {name} frame"));
        let hex = &line[prefix.len()..];
        assert_eq!(hex.len(), 8, "{name} frame digest width");
        assert!(u32::from_str_radix(hex, 16).is_ok());
    }
    // Individual controls also work outside the script report.
    let mut d = Desktop::new();
    let (x, y) = d.dock_button_center(AppId::Editor);
    assert!(d.handle_pointer(x, y));
    for ch in "aæ".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Backspace);
    assert_eq!(d.editor_text, "a");
    let (x, y) = d.dock_button_center(AppId::Images);
    assert!(d.handle_pointer(x, y));
    assert_eq!(d.image_index, 0);
    let _ = d.handle(Key::Left);
    assert_eq!(d.image_index, 2);
    let (x, y) = d.dock_button_center(AppId::Calculator);
    assert!(d.handle_pointer(x, y));
    let _ = d.handle(Key::Char('x'));
    assert_eq!(d.calc_expr, "");
    let _ = d.handle(Key::Char('7'));
    let _ = d.handle(Key::Char('-'));
    let _ = d.handle(Key::Char('2'));
    let _ = d.handle(Key::Enter);
    assert_eq!(d.calc_result(), "5");
}

#[test]
fn demo_desktop_a11y_and_render_are_deterministic() {
    let a = desktop_a11y();
    let b = desktop_a11y();
    assert_eq!(a, b);
    assert!(a[0].starts_with(
        "desktop theme=dark workspace=Hoved of=1 layout=tiling active=calculator notifications=1"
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
    // Floating mode and another viewport render without panics.
    let mut floating = Desktop::new();
    floating.set_viewport(1280, 800);
    floating.theme = Theme::Light;
    let (x, y) = floating.dock_button_center(AppId::Files);
    assert!(floating.handle_pointer(x, y));
    let (x, y) = floating.dock_button_center(AppId::Settings);
    assert!(floating.handle_pointer(x, y));
    assert_eq!(floating.viewport(), (1280, 800));
    let (w2, h2) = (1280, 800);
    let mut buf = std::vec![0u32; w2 * h2];
    let mut c = Canvas::new(&mut buf, w2 as u32, h2 as u32).unwrap();
    floating.render(&mut c);
    assert!(buf.iter().any(|&p| p != buf[0]));
}

#[test]
fn experience_scene_shows_a_verified_backup_and_all_features_pass() {
    let a11y = experience_a11y();
    assert!(
        a11y.iter()
            .any(|l| l == "backup open=true saved=true files=2 status=\"verifisert\"")
    );
    assert!(
        a11y.iter()
            .any(|l| l.starts_with("backup-file index=0 path=\"/notater.txt\""))
    );
    let mut px = vec![0u32; 1024 * 768];
    let mut c = Canvas::new(&mut px, 1024, 768).unwrap();
    experience_scene(&mut c);
    assert!(px.iter().any(|&p| p != px[0]));
    let features = experience_features();
    assert_eq!(
        features,
        vec![
            "experience-search: ok",
            "experience-timetravel: ok",
            "experience-undo: ok",
            "experience-clipboard: ok",
            "experience-session: ok",
            "experience-access: ok",
            "experience-backup: ok",
        ]
    );
    assert_eq!(experience_a11y(), experience_a11y());
}

#[test]
fn backup_manifest_detects_changes_and_restores_user_files() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Escape);
    assert_eq!(d.note_content(), "Hei");
    // Verify and restore are disabled before a backup exists.
    assert!(d.click_tool(Tool::Backup));
    assert!(d.backup_open);
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "backup open=true saved=false files=0 status=\"ingen\"")
    );
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "backup-button action=verify enabled=false")
    );
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "backup-button action=restore enabled=false")
    );
    assert!(!d.verify_backup());
    assert!(!d.restore_backup());
    assert_eq!(d.note_content(), "Hei");
    assert!(d.backup_action_center(3).is_none());
    // Create and verify.
    let (s0x, s0y) = d.backup_action_center(0).unwrap();
    assert!(d.handle_pointer(s0x, s0y));
    let (s1x, s1y) = d.backup_action_center(1).unwrap();
    assert!(d.handle_pointer(s1x, s1y));
    let lines = d.a11y();
    for line in [
        "backup open=true saved=true files=2 status=\"verifisert\"",
        "backup-file index=0 path=\"/notater.txt\" size=3 checksum=",
        "backup-file index=1 path=\"/utklipp.txt\" size=0 checksum=",
        "backup-button action=backup enabled=true",
        "backup-button action=verify enabled=true",
        "backup-button action=restore enabled=true",
    ] {
        assert!(
            lines.iter().any(|l| l == line || l.starts_with(line)),
            "missing {line}"
        );
    }
    // Keyboard: focus moves between the three actions and Enter verifies.
    let _ = d.handle(Key::Left);
    assert!(d.a11y().iter().any(|l| l.contains("status=\"verifisert\"")));
    let _ = d.handle(Key::Escape);
    assert!(!d.backup_open);
    // Change the note after the backup: verify must report a mismatch.
    open_via_dock(&mut d, AppId::Editor);
    let _ = d.handle(Key::Char('!'));
    let _ = d.handle(Key::Escape);
    assert_eq!(d.note_content(), "Hei!");
    assert!(d.click_tool(Tool::Backup));
    let (s1x, s1y) = d.backup_action_center(1).unwrap();
    assert!(d.handle_pointer(s1x, s1y));
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "backup open=true saved=true files=2 status=\"avvik\"")
    );
    // Restore brings back the backed-up note and closes the overlay.
    let (s2x, s2y) = d.backup_action_center(2).unwrap();
    assert!(d.handle_pointer(s2x, s2y));
    assert!(!d.backup_open);
    assert_eq!(d.note_content(), "Hei");
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "app app=editor chars=3 text=\"Hei\"")
    );
    // Verify passes again after the restore.
    assert!(d.click_tool(Tool::Backup));
    let (s1x, s1y) = d.backup_action_center(1).unwrap();
    assert!(d.handle_pointer(s1x, s1y));
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "backup open=true saved=true files=2 status=\"verifisert\"")
    );
    let _ = d.handle(Key::Escape);
    // The clipboard history is part of the backup and is restored losslessly,
    // including newlines and pin state.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    assert!(d.copy_active_to_clipboard());
    assert!(d.clipboard.copy("linje 1\nlinje 2"));
    assert!(d.clipboard.toggle_pin(0));
    assert!(d.create_backup());
    d.clipboard.clear();
    assert!(d.clipboard.is_empty());
    assert!(!d.verify_backup());
    assert!(d.restore_backup());
    assert_eq!(d.clipboard.len(), 2);
    assert_eq!(d.clipboard.current(), Some("linje 1\nlinje 2"));
    assert!(d.clipboard.entries()[0].pinned);
    assert_eq!(d.clipboard.entries()[1].text, "Hei");
    assert!(!d.clipboard.entries()[1].pinned);
    assert!(d.verify_backup());
    // A row can be skipped so only the selected files are restored.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Escape);
    assert!(d.copy_active_to_clipboard());
    assert!(d.create_backup());
    let _ = d.handle(Key::Char('!'));
    let _ = d.handle(Key::Escape);
    assert_eq!(d.note_content(), "Hei!");
    d.clipboard.clear();
    d.toggle_backup();
    // The first row is /notater.txt; Space skips it for restore.
    let _ = d.handle(Key::Space);
    assert!(
        d.a11y()
            .iter()
            .any(|l| l.contains("backup-file index=0 path=\"/notater.txt\"")
                && l.ends_with("include=false"))
    );
    let (s2x, s2y) = d.backup_action_center(2).unwrap();
    assert!(d.handle_pointer(s2x, s2y));
    assert_eq!(d.note_content(), "Hei!");
    assert_eq!(d.clipboard.current(), Some("Hei"));
    // Every row skipped refuses to restore.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    let _ = d.handle(Key::Char('x'));
    let _ = d.handle(Key::Escape);
    assert!(d.create_backup());
    d.backup_skip = vec![true; d.backup_rows()];
    assert!(!d.restore_backup());
    assert_eq!(d.backup_status, "ingen valgt");
}

#[test]
fn access_view_lists_declared_granted_and_denied_rights() {
    let mut d = Desktop::new();
    assert_eq!(d.access_len(), AppId::ALL.len() + 3);
    assert!(d.click_tool(Tool::Access));
    assert!(d.access_open);
    let lines = d.a11y();
    let expected = [
        "access open=true apps=11 selected=0",
        "access-app index=0 app zelqa.desktop.files: declared=- granted=- denied=- extra=-",
        "access-app index=7 app zelqa.desktop.browser: declared=- granted=- denied=- extra=-",
        "access-app index=8 app zelqa.limited: declared=perm.file.read = /notes/public.txt,perm.file.write = /notes/out.txt granted=perm.file.read = /notes/public.txt,perm.file.write = /notes/out.txt denied=- extra=-",
        "access-app index=9 app zelqa.trusted: declared=perm.device = 1af4:1001,perm.file.write = /system/config,perm.net = tcp,perm.net = udp,perm.registry = echo granted=perm.device = 1af4:1001,perm.net = tcp,perm.net = udp,perm.registry = echo denied=perm.file.write = /system/config extra=-",
        "access-app index=10 app zelqa.spinner: declared=- granted=- denied=- extra=-",
    ];
    for line in expected {
        assert!(lines.iter().any(|l| l == line), "missing {line}");
    }
    // Navigation wraps and a pointer click selects a row.
    let _ = d.handle(Key::Up);
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "access open=true apps=11 selected=10")
    );
    let _ = d.handle(Key::Down);
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "access open=true apps=11 selected=0")
    );
    let (rx, ry) = d.access_item_center(1).unwrap();
    assert!(d.handle_pointer(rx, ry));
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "access open=true apps=11 selected=1")
    );
    assert!(d.access_item_center(11).is_none());
    let _ = d.handle(Key::Escape);
    assert!(!d.access_open);
    // Overlays are mutually exclusive.
    d.toggle_access();
    d.toggle_control();
    assert!(d.control_open && !d.access_open);
    d.toggle_access();
    assert!(d.access_open && !d.control_open);
    d.toggle_search();
    assert!(!d.access_open);
    d.toggle_access();
    assert!(d.click_tool(Tool::Session));
    assert!(!d.access_open);
}

#[test]
fn session_roundtrips_workspaces_apps_and_clipboard() {
    let mut d = Desktop::new();
    d.new_workspace();
    d.switch_workspace(0);
    open_via_dock(&mut d, AppId::Editor);
    for ch in "notat".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    d.toggle_clipboard();
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    assert!(d.handle_pointer(cx, cy));
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Terminal);
    let text = d.to_session_text();
    assert!(text.starts_with("ZELQA-SESSION 2\n"));
    let restored = Desktop::restore_from_text(&text).expect("session restores");
    assert_eq!(restored.workspaces.len(), 2);
    assert_eq!(restored.current, 0);
    assert_eq!(restored.workspaces[1].name, "Arbeid 2");
    assert_eq!(restored.workspace().windows.len(), 2);
    assert_eq!(restored.workspace().windows[0].app, AppId::Editor);
    assert_eq!(restored.workspace().windows[1].app, AppId::Terminal);
    assert_eq!(
        restored.workspace().active,
        Some(restored.workspace().windows[1].id)
    );
    assert_eq!(restored.clipboard_len(), 1);
    assert_eq!(restored.clipboard.current(), Some("notat"));
    assert_eq!(restored.to_session().undo_depth, 5);
    assert_eq!(restored.to_session_text(), text);
    // Editing after a restore adds to the undo hint and re-saves stably.
    let mut changed = Desktop::restore_from_text(&text).unwrap();
    open_via_dock(&mut changed, AppId::Settings);
    let _ = changed.handle(Key::Enter);
    assert_eq!(changed.to_session().undo_depth, 6);
    // Invalid texts and inconsistent sessions are rejected.
    assert!(Desktop::restore_from_text("").is_err());
    assert!(Desktop::restore_from_text(&text[..text.len() / 2]).is_err());
    let mut bad = Session::new();
    bad.workspaces[0].active_app = Some(4);
    bad.active_app = Some(4);
    assert!(Desktop::restore_from_text(&bad.to_text()).is_err());

    // The session overlay saves and restores through the UI.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Files);
    assert!(d.click_tool(Tool::Session));
    assert!(d.session_open);
    let lines = d.a11y();
    assert!(lines.iter().any(|l| l
        == "session open=true saved=false workspaces=1 current=0 apps=2 active=settings clipboard=0 undo=0"));
    assert!(
        lines
            .iter()
            .any(|l| l == "session-button action=restore enabled=false")
    );
    let (save_x, save_y) = d.session_action_center(0).unwrap();
    assert!(d.handle_pointer(save_x, save_y));
    assert!(d.a11y().iter().any(|l| l.contains("saved=true")));
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Calculator);
    d.new_workspace();
    d.toggle_session();
    let (rx, ry) = d.session_action_center(1).unwrap();
    assert!(d.handle_pointer(rx, ry));
    assert!(!d.session_open);
    assert_eq!(d.workspaces.len(), 1);
    // Settings is where the session panel was opened from, so it was saved too.
    let apps: Vec<AppId> = d.workspace().windows.iter().map(|w| w.app).collect();
    assert_eq!(apps, [AppId::Files, AppId::Settings]);
    assert!(d.session_action_center(2).is_none());
    // A broken saved snapshot is rejected and leaves the desktop unchanged.
    d.toggle_session();
    d.saved_session = Some(String::from("ZELQA-SESSION 1\n"));
    let (rx, ry) = d.session_action_center(1).unwrap();
    assert!(d.handle_pointer(rx, ry));
    assert!(d.session_open);
    assert_eq!(d.workspace().windows.len(), 2);
    let _ = d.handle(Key::Escape);
}

#[test]
fn session_roundtrips_with_a_non_last_active_window() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    open_via_dock(&mut d, AppId::Files);
    let first = d.workspace().windows[0].id;
    d.workspace_mut().active = Some(first);
    let text = d.to_session_text();
    let restored = Desktop::restore_from_text(&text).expect("non-last active restores");
    assert_eq!(restored.workspace().windows.len(), 2);
    assert_eq!(restored.workspace().windows[0].app, AppId::Editor);
    assert_eq!(restored.workspace().windows[1].app, AppId::Files);
    assert_eq!(
        restored.workspace().active,
        Some(restored.workspace().windows[0].id)
    );
    assert_eq!(restored.to_session_text(), text);
}

#[test]
fn clipboard_history_copies_pastes_pins_and_clears_across_apps() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    d.toggle_clipboard();
    assert!(d.clipboard_open);
    let lines = d.a11y();
    assert!(
        lines
            .iter()
            .any(|l| l == "clipboard open=true selected=0 entries=0 pinned=0")
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "clipboard-button action=paste enabled=false")
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "clipboard-button action=copy enabled=true")
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "clipboard-button action=clear enabled=false")
    );
    assert!(d.clipboard_entry_center(0).is_none());
    assert!(d.clipboard_action_center(3).is_none());
    // Copy from the active editor with the overlay button.
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    assert!(d.handle_pointer(cx, cy));
    assert_eq!(d.clipboard_len(), 1);
    assert_eq!(d.clipboard.current(), Some("Hei"));
    // Enter pastes into the active editor and records an undo step.
    let undo_before = d.undo_depth();
    assert!(d.handle(Key::Enter));
    assert_eq!(d.editor_text, "HeiHei");
    assert_eq!(d.undo_depth(), undo_before + 1);
    assert!(d.undo());
    assert_eq!(d.editor_text, "Hei");
    // Copying the same text again keeps one deduplicated entry.
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    assert!(d.handle_pointer(cx, cy));
    assert_eq!(d.clipboard_len(), 1);
    // Pin and copy from the terminal, then clear unpinned entries.
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Terminal);
    for ch in "ls".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    d.toggle_clipboard();
    let _ = d.handle(Key::Space);
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    assert!(d.handle_pointer(cx, cy));
    assert_eq!(d.clipboard_len(), 2);
    assert_eq!(d.clipboard.current(), Some("ls"));
    assert!(d.clipboard.entries()[1].pinned);
    let (tx, ty) = d.clipboard_action_center(2).unwrap();
    assert!(d.handle_pointer(tx, ty));
    assert_eq!(d.clipboard_len(), 1);
    assert_eq!(d.clipboard.current(), Some("Hei"));
    // A pointer click on the pinned row pastes it into the terminal input.
    let (ex, ey) = d.clipboard_entry_center(0).unwrap();
    assert!(d.handle_pointer(ex, ey));
    assert_eq!(d.term_input, "lsHei");
    // Overlays are mutually exclusive and a click outside closes the panel.
    let _ = d.handle(Key::Escape);
    d.toggle_clipboard();
    assert!(d.clipboard_open);
    let (x, y) = d.control_button_center();
    assert!(d.handle_pointer(x, y));
    assert!(!d.clipboard_open && d.control_open);
    d.toggle_control();
    d.toggle_control();
    d.toggle_clipboard();
    assert!(d.clipboard_open && !d.control_open);
    assert!(d.click_tool(Tool::Search));
    assert!(!d.clipboard_open && d.search_open);
    assert!(d.handle_pointer(4, 4));
    assert!(!d.search_open);
    // An app without copyable text cannot copy; an empty history cannot paste.
    let mut e = Desktop::new();
    open_via_dock(&mut e, AppId::Monitor);
    e.toggle_clipboard();
    let (cx, cy) = e.clipboard_action_center(1).unwrap();
    assert!(e.handle_pointer(cx, cy));
    assert_eq!(e.clipboard_len(), 0);
    assert!(!e.paste_clipboard_selected());
    let _ = e.handle(Key::Escape);
}

#[test]
fn undo_history_covers_edits_files_calculator_and_settings() {
    let mut d = Desktop::new();
    assert!(!d.undo());
    assert!(!d.redo());
    open_via_dock(&mut d, AppId::Editor);
    for ch in "ab".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    assert_eq!(d.editor_text, "ab");
    assert_eq!(d.undo_depth(), 2);
    assert!(d.undo());
    assert_eq!(d.editor_text, "a");
    assert_eq!((d.undo_depth(), d.redo_depth()), (1, 1));
    assert!(d.undo());
    assert_eq!(d.editor_text, "");
    assert!(!d.undo());
    assert!(d.redo());
    assert_eq!(d.editor_text, "a");
    // A new edit discards the redo branch.
    let _ = d.handle(Key::Char('c'));
    assert_eq!(d.editor_text, "ac");
    assert_eq!(d.redo_depth(), 0);
    assert!(!d.redo());

    // Files, calculator and settings share the same stack.
    open_via_dock(&mut d, AppId::Files);
    let _ = d.handle(Key::Down);
    assert_eq!(d.files_selected, 1);
    open_via_dock(&mut d, AppId::Calculator);
    for ch in "1+2".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    assert_eq!(d.calc_result(), "3");
    assert!(d.undo_depth() >= 7);
    open_via_dock(&mut d, AppId::Settings);
    let _ = d.handle(Key::Enter);
    assert_eq!(d.theme, Theme::Light);

    // Open the history overlay from the panel and undo through the buttons.
    assert!(d.click_tool(Tool::History));
    assert!(d.history_open);
    let lines = d.a11y();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("history open=true") && l.contains("last=\"settings\""))
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "history-button action=undo enabled=true")
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "history-button action=redo enabled=false")
    );
    let (ux, uy) = d.history_action_center(0).unwrap();
    assert!(d.handle_pointer(ux, uy));
    assert_eq!(d.theme, Theme::Dark);
    assert!(d.history_open);
    let _ = d.handle(Key::Escape);
    assert!(!d.history_open);
    assert!(d.history_action_center(2).is_none());

    // The history overlay and the other overlays are mutually exclusive.
    d.toggle_history();
    let (x, y) = d.control_button_center();
    assert!(d.handle_pointer(x, y));
    assert!(!d.history_open);
    assert!(d.control_open);
    d.toggle_history();
    assert!(d.history_open && !d.control_open);
    d.toggle_search();
    assert!(!d.history_open);
    d.toggle_history();
    d.toggle_timetravel();
    assert!(!d.history_open);
    // Undo restores calculator state as well.
    let mut c = Desktop::new();
    open_via_dock(&mut c, AppId::Calculator);
    for ch in "9*9".chars() {
        let _ = c.handle(Key::Char(ch));
    }
    let _ = c.handle(Key::Enter);
    assert_eq!(c.calc_result(), "81");
    assert!(c.undo());
    assert_eq!(
        (c.calc_expr.as_str(), c.calc_result().as_str()),
        ("9*9", "0")
    );
    assert!(c.undo());
    assert_eq!(c.calc_expr, "9*");
    assert!(c.undo());
    assert_eq!(c.calc_expr, "9");
    assert!(c.undo());
    assert_eq!(c.calc_expr, "");
    assert!(!c.undo());
    assert!(c.redo());
    assert_eq!(c.calc_expr, "9");
}

#[test]
fn time_travel_saves_lists_and_rolls_back_a_note() {
    let mut d = Desktop::new();
    assert_eq!(d.note_revisions().len(), 3);
    assert_eq!(d.note_content(), "Ferdig notat\nblåbærsyltetøy æøå\n");
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    // Escape saves the changed buffer as a new revision.
    assert!(d.handle(Key::Escape));
    assert_eq!(d.note_revisions().len(), 4);
    assert_eq!(d.note_content(), "Hei");
    assert_eq!(d.note_revisions()[3].label, "lagret");
    assert_eq!(d.note_revisions()[3].timestamp, 4000);
    assert_eq!(d.note_revisions()[3].size, 3);
    assert_eq!(
        d.note_revisions()[3].checksum,
        zelqa_experience::checksum(b"Hei")
    );
    // Saving unchanged content records nothing.
    assert!(!d.handle(Key::Escape));
    assert_eq!(d.note_revisions().len(), 4);

    // Open the timeline from the panel; the newest revision is selected.
    assert!(d.click_tool(Tool::TimeTravel));
    assert!(d.timetravel_open);
    let lines = d.a11y();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("timetravel file=\"/notater.txt\" selected=3 revisions=4"))
    );
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.starts_with("timetravel-revision "))
            .count(),
        4
    );
    // Selecting the newest revision and pressing Enter changes nothing.
    let _ = d.handle(Key::Enter);
    assert!(!d.timetravel_open);
    assert_eq!(d.note_revisions().len(), 4);
    assert_eq!(
        d.notifications.last().unwrap().body,
        "Nyeste versjon er aktiv"
    );

    // Select the second revision and roll back to it.
    d.toggle_timetravel();
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Enter);
    assert!(!d.timetravel_open);
    assert_eq!(d.note_revisions().len(), 5);
    assert_eq!(d.note_revisions()[4].label, "rollback");
    assert_eq!(d.note_content(), "Andre utkast\nblåbærsyltetøy\n");
    assert_eq!(d.editor_text, "Andre utkast\nblåbærsyltetøy\n");
    assert_eq!(d.workspace().windows[0].app, AppId::Editor);
    assert_eq!(
        d.notifications.last().unwrap().body,
        "Rullet tilbake til andre"
    );
    assert!(
        d.a11y()
            .last()
            .unwrap()
            .contains("text=\"Andre utkast\\nblåbærsyltetøy\\n\"")
    );

    // Pointer click on the oldest revision restores the first draft.
    d.toggle_timetravel();
    let (hx, hy) = d.timetravel_item_center(0).unwrap();
    assert!(d.handle_pointer(hx, hy));
    assert_eq!(d.note_content(), "Første utkast\n");
    assert_eq!(d.editor_text, "Første utkast\n");
    assert_eq!(d.note_revisions().len(), 6);
    assert!(d.timetravel_item_center(9).is_none());
    // A click outside the panel closes the timeline without a change.
    d.toggle_timetravel();
    assert!(d.handle_pointer(4, 4));
    assert!(!d.timetravel_open);
    assert_eq!(d.note_revisions().len(), 6);
}

#[test]
fn system_search_ranks_navigates_and_opens_items() {
    let mut d = Desktop::new();
    assert!(d.click_tool(Tool::Search));
    assert!(d.search_open);
    assert!(!d.control_open);
    assert!(d.search_item_center(0).is_none());
    let summary = |d: &Desktop| {
        d.a11y()
            .into_iter()
            .find(|l| l.starts_with("search "))
            .unwrap()
    };
    assert!(summary(&d).contains("query=\"\" selected=0 matches=0 shown=0"));
    // Prefix hits are case-insensitive and ranked before substrings.
    for ch in "FJ".chars() {
        assert!(d.handle(Key::Char(ch)));
    }
    let items: alloc::vec::Vec<String> = d
        .a11y()
        .into_iter()
        .filter(|l| l.starts_with("search-item "))
        .collect();
    assert_eq!(items.len(), 2);
    assert!(items[0].contains("index=0 path=\"/Bilder/Fjell.png\" rank=prefix"));
    assert!(items[1].contains("index=1 path=\"/Bilder/Fjord.png\" rank=prefix"));
    assert!(d.search_item_center(2).is_none());
    // Navigation wraps around the result list.
    assert!(d.handle(Key::Down));
    assert!(d.handle(Key::Down));
    assert!(summary(&d).contains("selected=0"));
    assert!(d.handle(Key::Up));
    assert!(summary(&d).contains("selected=1"));
    // Backspace edits the query and resets the selection.
    assert!(d.handle(Key::Backspace));
    assert!(summary(&d).contains("query=\"F\" selected=0"));
    for ch in "iq".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    // "Fiq" matches nothing on the desktop.
    assert!(summary(&d).contains("matches=0 shown=0"));
    assert_eq!(
        d.a11y()
            .iter()
            .filter(|l| l.starts_with("search-item "))
            .count(),
        0
    );
    let _ = d.handle(Key::Escape);
    assert!(!d.search_open);

    // Exact and substring ranks for one query pair.
    d.toggle_search();
    for ch in "notater.txt".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    assert!(
        d.a11y()
            .iter()
            .any(|l| l.contains("path=\"/notater.txt\" rank=exact"))
    );
    an_open_search(&mut d, "tater");
    assert!(
        d.a11y()
            .iter()
            .any(|l| l.contains("path=\"/notater.txt\" rank=substring"))
    );
    // Opening a text file through pointer input uses the Files app row.
    let (hx, hy) = d.search_item_center(0).unwrap();
    assert!(d.handle_pointer(hx, hy));
    assert!(!d.search_open);
    assert_eq!(d.search_last_opened(), Some("/notater.txt"));
    assert_eq!(d.workspace().windows[0].app, AppId::Files);
    assert_eq!(d.files_selected, 3);
    assert_eq!(d.notifications.last().unwrap().body, "Åpnet notater.txt");
    // The palette and search overlay are mutually exclusive; a click outside
    // the search panel closes it.
    d.toggle_search();
    let (x, y) = d.control_button_center();
    assert!(d.handle_pointer(x, y));
    assert!(d.control_open);
    assert!(!d.search_open);
    assert!(d.click_tool(Tool::Search));
    assert!(d.search_open);
    assert!(!d.control_open);
    assert!(d.handle_pointer(4, 4));
    assert!(!d.search_open);
    // An image scene opens with the matching image index.
    d.toggle_search();
    for ch in "skog.png".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    assert!(
        d.a11y()
            .iter()
            .any(|l| l.contains("path=\"/Bilder/Skog.png\" rank=exact"))
    );
    let _ = d.handle(Key::Enter);
    assert_eq!(d.image_index, 2);
    assert_eq!(d.workspace().windows.last().unwrap().app, AppId::Images);
}

fn an_open_search(d: &mut Desktop, query: &str) {
    if !d.search_open {
        d.toggle_search();
    }
    d.search_query.clear();
    for ch in query.chars() {
        let _ = d.handle(Key::Char(ch));
    }
}

#[test]
fn fuzzed_keys_and_pointers_never_panic_and_keep_invariants() {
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
        match rnd() % 22 {
            0 => d.open_app(AppId::ALL[(rnd() as usize) % AppId::ALL.len()]),
            1 => d.toggle_control(),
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
            9 => {
                let _ = d.submit_system_stats(SystemStats::new(rnd() % 140, rnd() % 3000, 2048));
            }
            10 => d.toggle_search(),
            11 => {
                if let Some((x, y)) = d.search_item_center((rnd() as usize) % 10) {
                    let _ = d.handle_pointer(x, y);
                }
            }
            15 => d.toggle_timetravel(),
            16 => d.toggle_history(),
            17 => {
                let _ = d.undo();
            }
            18 => {
                let _ = d.redo();
            }
            19 => d.toggle_clipboard(),
            20 => d.toggle_session(),
            21 => d.toggle_access(),
            22 => d.toggle_backup(),
            12..=14 => {
                let x = (rnd() % 1300) as i32;
                let y = (rnd() % 850) as i32;
                let _ = d.handle_pointer(x, y);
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
        assert!(d.settings_index < ROWS.len());
        assert!(d.term_history_pos <= d.term_history.len());
        assert!(d.viewport_w > 0 && d.viewport_h > 0);
        assert!(!(d.control_open && d.search_open));
        assert!(d.search_selected < d.finder_results().len().max(1));
        assert!(d.timetravel_selected < d.notes.timeline.len().max(1));
        assert_eq!(d.notes.contents.len(), d.notes.timeline.len());
        assert!(d.notes.timeline.len() >= NOTES_SEED.len());
        assert!(!(d.timetravel_open && (d.control_open || d.search_open)));
        assert!(d.history_focus <= 1);
        assert_eq!(d.undo_snapshot().split('|').count(), 12);
        assert!(!(d.history_open && (d.control_open || d.search_open || d.timetravel_open)));
        assert!(
            !(d.clipboard_open
                && (d.control_open || d.search_open || d.timetravel_open || d.history_open))
        );
        if d.clipboard.is_empty() {
            assert_eq!(d.clipboard_selected, 0);
        } else {
            assert!(d.clipboard_selected < d.clipboard.len());
        }
        assert!(d.to_session().validate().is_ok());
        assert!(d.session_focus <= 1);
        assert!(d.access_selected < d.access_report.apps().len().max(1));
        assert!(
            !(d.access_open
                && (d.control_open
                    || d.search_open
                    || d.timetravel_open
                    || d.history_open
                    || d.clipboard_open
                    || d.session_open
                    || d.backup_open))
        );
        assert!(
            !(d.backup_open
                && (d.control_open
                    || d.search_open
                    || d.timetravel_open
                    || d.history_open
                    || d.clipboard_open
                    || d.session_open))
        );
        assert!(
            !(d.session_open
                && (d.control_open
                    || d.search_open
                    || d.timetravel_open
                    || d.history_open
                    || d.clipboard_open))
        );
        if let Some(s) = d.system_stats {
            assert!(s.cpu_pct <= 100);
            assert!(s.ram_mb <= s.ram_total_mb);
            assert!(s.ram_total_mb >= 1);
        }
    }
}

#[test]
fn browser_keyboard_navigates_links_and_history() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Browser);
    assert_eq!(d.browser_page(), "hjem");
    assert_eq!(d.browser_url(), "zelqa://hjem");
    assert!(d.handle(Key::Tab));
    assert_eq!(d.browser.form.focus.as_deref(), Some("link:artikkel.html"));
    assert!(d.handle(Key::Enter));
    assert_eq!(d.browser_page(), "artikkel");
    assert_eq!(d.browser_status(), "Klar");
    // Back link on the article goes home; history forward returns.
    assert!(d.handle(Key::Tab));
    assert_eq!(d.browser.form.focus.as_deref(), Some("link:hjem.html"));
    assert!(d.handle(Key::Enter));
    assert_eq!(d.browser_page(), "hjem");
    assert!(d.browser_back());
    assert_eq!(d.browser_page(), "artikkel");
    assert!(d.browser_forward());
    assert_eq!(d.browser_page(), "hjem");
    assert!(!d.browser_forward());
    assert!(!d.browser_navigate("ukjent"));
    assert_eq!(d.browser_page(), "hjem");
    assert_eq!(d.browser_status(), "Fant ikke siden: ukjent");
    assert!(d.browser_navigate("skjema.html"));
    assert_eq!(d.browser_page(), "skjema");
}

#[test]
fn browser_form_and_javascript_run_through_real_keys() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Browser);
    assert!(d.browser_navigate("skjema"));
    assert!(d.handle(Key::Tab)); // navn
    for ch in "Åse".chars() {
        assert!(d.handle(Key::Char(ch)));
    }
    assert_eq!(d.browser_input("navn"), "Åse");
    assert!(d.handle(Key::Space));
    for ch in "Berg".chars() {
        assert!(d.handle(Key::Char(ch)));
    }
    assert_eq!(d.browser_input("navn"), "Åse Berg");
    assert!(d.handle(Key::Backspace));
    assert_eq!(d.browser_input("navn"), "Åse Ber");
    assert!(d.handle(Key::Char('g')));
    assert!(d.handle(Key::Tab)); // abonner
    assert!(d.handle(Key::Space));
    assert!(
        d.a11y()
            .iter()
            .any(|l| l.contains("kind=checkbox id=\"abonner\" checked=true"))
    );
    assert!(d.handle(Key::Tab)); // send
    assert!(d.handle(Key::Enter));
    assert_eq!(
        d.browser_text("svar"),
        Some("Takk, Åse Berg! Du får nyheter.")
    );
    assert!(d.handle(Key::Tab)); // teller
    assert!(d.handle(Key::Enter));
    assert!(d.handle(Key::Enter));
    assert_eq!(d.browser_text("tall"), Some("Talt 2 ganger"));
    assert!(d.handle(Key::Escape));
    assert!(d.browser.form.focus.is_none());
    let joined = browser_script_report().join("\n");
    assert!(joined.contains("browser typed value=\"Åse\""));
    assert!(joined.contains("browser submit text=\"Takk, Åse! Du får nyheter.\""));
    assert!(joined.contains("browser counter text=\"Talt 2 ganger\""));
}

#[test]
fn browser_pointer_follows_link_and_toggles_checkbox() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Browser);
    let (cx, cy) = d.window_control_center(1, 1).unwrap();
    assert!(d.handle_pointer(cx, cy));
    let (w, h) = d.viewport();
    let k = d.k();
    let ws = d.workspace();
    let win = ws.windows.iter().find(|w| w.id == 1).unwrap();
    let rect = window_rect(win, 0, 1, desktop_area(w, h, k), k, ws.layout);
    let content = window_content(rect, k);
    let bar = BROWSER_BAR * k;
    let page = Rect::new(content.x, content.y + bar, content.w, content.h - bar);
    let layout = d.browser_layout(page.w, d.browser_page_palette());
    let link = layout
        .interactive
        .iter()
        .find(|i| matches!(i.action, zelqa_browser::layout::Action::Link { .. }))
        .unwrap();
    let lx = page.x + link.rect.x + 2;
    let ly = page.y + link.rect.y + 2;
    assert!(d.handle_pointer(lx, ly));
    assert_eq!(d.browser_page(), "artikkel");
    // Toolbar back button returns to the start page.
    let back_x = content.x + 10;
    let back_y = content.y + 10;
    assert!(d.handle_pointer(back_x, back_y));
    assert_eq!(d.browser_page(), "hjem");
    // Checkbox on the form page.
    assert!(d.browser_navigate("skjema"));
    let layout = d.browser_layout(page.w, d.browser_page_palette());
    let checkbox = layout
        .interactive
        .iter()
        .find(|i| matches!(i.action, zelqa_browser::layout::Action::Checkbox { .. }))
        .unwrap();
    assert!(d.handle_pointer(page.x + checkbox.rect.x + 2, page.y + checkbox.rect.y + 2));
    assert!(
        d.a11y()
            .iter()
            .any(|l| l.contains("kind=checkbox id=\"abonner\" checked=true"))
    );
}

#[test]
fn browser_scenes_render_distinct_golden_frames() {
    let render = |scene: fn(&mut Canvas<'_>)| {
        let mut buf = vec![0u32; 1024 * 768];
        {
            let mut c = Canvas::new(&mut buf, 1024, 768).unwrap();
            scene(&mut c);
        }
        buf
    };
    let home = render(browser_scene);
    let article = render(browser_article_scene);
    let form = render(browser_form_scene);
    assert_ne!(home, article);
    assert_ne!(article, form);
    assert_ne!(home, form);
    let a11y = browser_scene_a11y("skjema").join("\n");
    assert!(a11y.contains("app app=browser page=\"skjema\""));
    assert!(a11y.contains("browser-text id=\"tall\" text=\"Talt 2 ganger\""));
    assert!(a11y.contains("kind=text id=\"navn\" value=\"Åse\""));
    assert!(a11y.contains("kind=checkbox id=\"abonner\" checked=true"));
    assert!(
        browser_scene_a11y("hjem")
            .join("\n")
            .contains("page=\"hjem\"")
    );
    assert!(
        browser_scene_a11y("artikkel")
            .join("\n")
            .contains("page=\"artikkel\"")
    );
}

#[test]
fn clicking_the_background_row_changes_the_wallpaper_and_the_session_keeps_it() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    open_via_dock(&mut d, AppId::Settings);
    let k = d.k();
    let (id, window) = {
        let ws = d.workspace();
        let win = &ws.windows[0];
        (
            win.id,
            window_rect(win, 0, 1, desktop_area(1280, 800, k), k, ws.layout),
        )
    };
    let row = settings_row_rect(window_content(window, k), 3, k);
    let (x, y) = center(row);
    let before = d.frame_digest();

    assert!(d.handle_pointer(x, y));
    assert_eq!(
        d.wallpaper(),
        0,
        "a click beside the pictures changes nothing"
    );
    assert!(d.handle(Key::Enter));
    assert_eq!(d.wallpaper(), 1, "the key picks the next wallpaper");
    assert_eq!(d.workspace().active, Some(id));
    assert_ne!(d.frame_digest(), before, "the screen shows the new one");
    let line = d.a11y().last().cloned().unwrap_or_default();
    assert!(
        line.contains("row=\"Bakgrunn\"") && line.ends_with("wallpaper=Titan"),
        "{line}"
    );

    let restored = Desktop::restore_from_text(&d.to_session_text()).expect("session");
    assert_eq!(restored.wallpaper(), 1);

    assert!(d.undo());
    assert_eq!(d.wallpaper(), 0, "undo goes back to the previous one");
}

#[test]
fn files_columns_never_run_into_each_other() {
    for k in 1..=3 {
        let regular = |size| style(size, ts::WEIGHT_REGULAR, k);
        let (mut with, mut without) = (0, 0);
        for width in 220..1400 {
            let r = Rect::new(40, 80, width * k, 400 * k);
            let columns = files_columns(r, k);
            if let Some(side) = columns.sidebar {
                with += 1;
                for place in PLACES {
                    let end = r.x + 28 * k + text_w(place, regular(ts::CAPTION));
                    assert!(end < r.x + side, "{place} leaves the sidebar at {width}");
                }
                assert!(r.x + side < columns.name - 30 * k);
            } else {
                without += 1;
            }
            for f in FILES {
                let name_end = columns.name + text_w(f.name, regular(ts::BODY));
                assert!(name_end < columns.kind, "{} at {width}", f.name);
                let kind_end = columns.kind + text_w(f.kind, regular(ts::CAPTION));
                assert!(kind_end <= r.x + r.w, "{} at {width}", f.kind);
            }
        }
        assert!(with > 0 && without > 0, "both layouts were seen");
    }
}

#[test]
fn notifications_leave_titles_and_window_buttons_alone() {
    for (w, h) in [(1024, 768), (1280, 800), (1920, 1080), (2560, 1440)] {
        let k = scale_for(w as u32, h as u32) as i32;
        let area = desktop_area(w, h, k);
        for i in 0..3 {
            let card = notification_rect(i, w, h, k);
            // Three tiled or one maximised window: all have their title bar here.
            assert!(card.y > area.y + TITLE_H * k, "card {i} at {w}x{h}");
            assert!(card.y + card.h <= dock_rect(w, h, k).y);
            assert!(card.x > 0 && card.x + card.w <= w);
        }
    }
}

/// The calculator is used with the mouse: every key does what it says.
#[test]
fn calculator_keys_can_be_clicked() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Calculator);
    let area = desktop_area(d.viewport_w, d.viewport_h, 1);
    let ws = d.workspace();
    let content = window_content(
        window_rect(&ws.windows[0], 0, 1, area, 1, LayoutMode::Floating),
        1,
    );
    let press = |d: &mut Desktop, key: char| {
        let i = CALC_KEYS.iter().position(|&c| c == key).unwrap();
        let (x, y) = center(calc_key_rect(content, i, 1));
        assert!(d.handle_pointer(x, y), "{key}");
    };
    for key in "12*30=".chars() {
        press(&mut d, key);
    }
    assert_eq!(d.calc_result(), "360");
    press(&mut d, 'C');
    assert_eq!((d.calc_expr.as_str(), d.calc_result().as_str()), ("", "0"));
    for key in "987-654=".chars() {
        press(&mut d, key);
    }
    assert_eq!(d.calc_result(), "333");
}

/// A click on a background's picture picks exactly that one, and Undo takes it back.
#[test]
fn clicking_a_picture_in_settings_picks_that_wallpaper() {
    let mut d = Desktop::new();
    assert!(d.wallpaper_thumb_center(0).is_none());
    open_via_dock(&mut d, AppId::Settings);
    for choice in [3, 11, 1, 6, 4, 9, 2, 10, 5, 8, 7, 0, 2] {
        let (x, y) = d.wallpaper_thumb_center(choice).unwrap();
        assert!(d.handle_pointer(x, y));
        assert_eq!(d.wallpaper(), choice);
    }
    assert!(d.undo());
    assert_eq!(d.wallpaper(), 0);
}

#[test]
fn the_keys_go_through_every_wallpaper_and_each_is_kept() {
    let count = look::WALLPAPERS.len();
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Settings);
    while d.settings_index != Row::Wallpaper as usize {
        assert!(d.handle(Key::Down));
    }
    for step in 1..=count {
        assert!(d.handle(Key::Enter));
        assert_eq!(d.wallpaper(), step % count);
    }
    assert!(d.handle(Key::Left));
    assert_eq!(d.wallpaper(), count - 1);
    assert!(d.handle(Key::Left));
    assert!(d.handle(Key::Right));
    assert_eq!(d.wallpaper(), count - 1);
    let restored = Desktop::restore_from_text(&d.to_session_text()).expect("session");
    assert_eq!(restored.wallpaper(), count - 1);
    // Undo goes back through the last ones, which are beyond the first six.
    assert!(d.undo());
    assert_eq!(d.wallpaper(), count - 2);
    assert!(d.undo());
    assert_eq!(d.wallpaper(), count - 1);
}

#[test]
fn left_and_right_change_the_wallpaper_on_its_own_row_only() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Settings);
    for (at, row) in ROWS.into_iter().enumerate() {
        assert_eq!(d.settings_index, at);
        if row != Row::Wallpaper {
            d.handle(Key::Right);
            d.handle(Key::Left);
            d.handle(Key::Left);
            assert_eq!(d.wallpaper(), 0, "{}", row.name());
        }
        assert!(d.handle(Key::Down));
    }
}

#[test]
fn a_wallpaper_picked_in_the_control_center_can_be_undone() {
    let mut d = Desktop::new();
    d.toggle_control();
    let first = control::ITEMS - 4 - look::WALLPAPERS.len();
    let (x, y) = d.control_item_center(first + 8).unwrap();
    assert!(d.handle_pointer(x, y));
    assert_eq!((d.wallpaper(), d.undo_depth()), (8, 1));
    assert_eq!(d.history_last_action, "settings");
    // The same one again is no change, and nothing to undo.
    assert!(d.handle_pointer(x, y));
    assert_eq!(d.undo_depth(), 1);
    assert!(d.undo());
    assert_eq!(d.wallpaper(), 0);
}

/// The ring in the control center is around the chosen picture, whichever it is.
#[test]
fn the_control_center_rings_the_chosen_wallpaper() {
    let drawn = |choice: usize| {
        let mut d = Desktop::new();
        d.wallpaper = choice;
        d.toggle_control();
        let mut px = vec![0u32; 1280 * 800];
        let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
        let p = d.theme.appearance().palette();
        // Without the wallpaper behind, so that only the panel differs.
        c.fill(p.surface);
        d.draw_control(&mut c, 1, p);
        px
    };
    let first = control::ITEMS - 4 - look::WALLPAPERS.len();
    let around = |choice: usize| {
        let r = control::item_rect(first + choice, 1280, 1);
        Rect::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2)
    };
    let (zero, nine) = (drawn(0), drawn(9));
    for choice in [0, 9] {
        assert!(differs(&zero, &nine, 1280, around(choice)), "{choice}");
    }
    for choice in [3, 7, 11] {
        assert!(!differs(&zero, &nine, 1280, around(choice)), "{choice}");
    }
}

#[test]
fn every_picture_in_the_control_center_picks_its_own_wallpaper() {
    let mut d = Desktop::new();
    d.toggle_control();
    let first = control::ITEMS - 4 - look::WALLPAPERS.len();
    for choice in (0..look::WALLPAPERS.len()).rev() {
        let (x, y) = d.control_item_center(first + choice).unwrap();
        assert!(d.handle_pointer(x, y));
        assert_eq!(d.wallpaper(), choice);
    }
}

/// Each picture in both pickers is of the wallpaper a click on it chooses.
#[test]
fn both_pickers_draw_the_wallpaper_each_place_stands_for() {
    use look::{THUMB_H, THUMB_W, thumb_pixel};
    let count = look::WALLPAPERS.len();
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    open_via_dock(&mut d, AppId::Settings);
    let settings: Vec<(i32, i32)> = (0..count)
        .map(|i| d.wallpaper_thumb_center(i).unwrap())
        .collect();
    let mut open = Desktop::new();
    open.set_viewport(1280, 800);
    open.toggle_control();
    let first = control::ITEMS - 4 - count;
    let control: Vec<(i32, i32)> = (0..count)
        .map(|i| open.control_item_center(first + i).unwrap())
        .collect();
    for (desktop, places) in [(&d, settings), (&open, control)] {
        let mut px = vec![0u32; 1280 * 800];
        let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
        desktop.render(&mut c);
        // A small square at the middle of each place, against the middle of every picture.
        for (place, &(x, y)) in places.iter().enumerate() {
            let apart = |choice: usize| -> u32 {
                let mut sum = 0;
                for dy in -8..8 {
                    for dx in -12..12 {
                        let a = c.get(x + dx, y + dy).unwrap();
                        let tx = (THUMB_W as i32 / 2 + dx * 2) as usize;
                        let ty = (THUMB_H as i32 / 2 + dy * 2) as usize;
                        let b = thumb_pixel(choice, tx, ty);
                        sum += u32::from(b.g.abs_diff((a >> 8) as u8));
                    }
                }
                sum
            };
            let best = (0..count).min_by_key(|&i| apart(i)).unwrap();
            assert_eq!(best, place);
        }
    }
}

/// A window too narrow or too low for the pictures names the chosen one in a row like
/// the others, and a click on it steps to the next.
#[test]
fn a_small_settings_window_names_the_wallpaper() {
    let k = 1;
    for (w, h) in [(268, 562), (354, 594), (461, 594), (700, 280)] {
        let content = Rect::new(0, 0, w, h);
        assert!(!settings::shows_pictures(content, k), "{w}x{h}");
        let row = settings_row_rect(content, Row::Wallpaper as usize, k);
        let other = settings_row_rect(content, Row::DarkTheme as usize, k);
        assert_eq!(row.h, other.h, "{w}x{h}");
        assert!(settings::thumb_at(content, row.x + row.w - 30, row.y + row.h / 2, k).is_none());
    }
    assert!(settings::shows_pictures(Rect::new(0, 0, 462, 320), k));
    // In a real small window, a click on the row steps to the next one.
    let mut d = Desktop::new();
    d.set_viewport(800, 600);
    open_via_dock(&mut d, AppId::Settings);
    assert!(d.wallpaper_thumb_center(0).is_none());
    let (x, y) = d.settings_row_center(Row::Wallpaper).unwrap();
    for step in 1..=2 {
        assert!(d.handle_pointer(x, y));
        assert_eq!(d.wallpaper(), step);
    }
}

/// Settings drawn on a blank canvas of `w`x`h` with wallpaper `choice` chosen.
fn settings_drawn(choice: usize, w: i32, h: i32) -> Vec<u32> {
    let mut d = Desktop::new();
    d.wallpaper = choice;
    let mut px = vec![0u32; (w * h) as usize];
    let mut c = Canvas::new(&mut px, w as u32, h as u32).unwrap();
    let p = Theme::Dark.appearance().palette();
    d.draw_settings(&mut c, Rect::new(0, 0, w, h), 1, p);
    px
}

/// Whether anything differs between two pictures of width `w` inside `r`.
fn differs(a: &[u32], b: &[u32], w: i32, r: Rect) -> bool {
    (r.y..r.y + r.h).any(|y| {
        let from = (y * w + r.x) as usize;
        a[from..from + r.w as usize] != b[from..from + r.w as usize]
    })
}

#[test]
fn settings_names_and_rings_the_chosen_wallpaper() {
    // Wide: the name under the row's name, and a ring around the chosen picture.
    let (w, h) = (640, 460);
    let content = Rect::new(0, 0, w, h);
    let row = settings_row_rect(content, Row::Wallpaper as usize, 1);
    let name = Rect::new(row.x + 48, row.y + row.h / 2 + 10, 120, 16);
    let (first, later) = (settings_drawn(0, w, h), settings_drawn(9, w, h));
    assert!(differs(&first, &later, w, name), "the name");
    // Around a picture, outside its own two pixels of ring and picture.
    let around = |choice: usize| {
        let (x, y) = (0..w)
            .step_by(4)
            .flat_map(|x| (row.y..row.y + row.h).step_by(4).map(move |y| (x, y)))
            .filter(|&(x, y)| settings::thumb_at(content, x, y, 1) == Some(choice))
            .fold((i32::MAX, i32::MAX), |m, at| (m.0.min(at.0), m.1.min(at.1)));
        Rect::new(x - 4, y - 4, 10, 10)
    };
    for choice in [0, 9] {
        assert!(differs(&first, &later, w, around(choice)), "ring {choice}");
    }
    assert!(!differs(&first, &later, w, around(4)), "no ring elsewhere");
    // Narrow: the name stands at the right end of an ordinary row.
    let (w, h) = (300, 460);
    let row = settings_row_rect(Rect::new(0, 0, w, h), Row::Wallpaper as usize, 1);
    let end = Rect::new(row.x + row.w - 90, row.y + 4, 78, row.h - 8);
    let drawn = settings_drawn(2, w, h);
    assert!(differs(&settings_drawn(3, w, h), &drawn, w, end));
    let blank = drawn[(row.y * w + w - 40 + 6 * w) as usize];
    let ink = (end.y..end.y + end.h)
        .flat_map(|y| (end.x..end.x + end.w).map(move |x| (y * w + x) as usize))
        .filter(|&i| drawn[i] != blank)
        .count();
    assert!(ink > 20, "{ink}");
}

#[test]
fn the_control_center_says_which_wallpaper_is_chosen() {
    let mut d = Desktop::new();
    d.wallpaper = 9;
    d.toggle_control();
    let chosen: Vec<String> = d
        .a11y()
        .into_iter()
        .filter(|l| l.starts_with("control-wallpaper") && l.ends_with("chosen=true"))
        .collect();
    assert_eq!(chosen.len(), 1);
    assert!(chosen[0].contains("name=\"Bjørk\""), "{chosen:?}");
}

#[test]
fn the_chosen_wallpaper_is_the_one_drawn_also_after_a_change() {
    let (w, h) = (640u32, 400u32);
    for choice in [0, 9] {
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w, h).unwrap();
        look::wallpaper(&mut c, choice);
        assert!(px == look::wallpaper_pixels(choice, w, h), "{choice}");
    }
    // The kept parts of the picture are made again when the wallpaper changes.
    let mut d = demo_desktop();
    d.set_viewport(w as i32, h as i32);
    let mut layers = layers::Layers::default();
    let mut px = vec![0u32; (w * h) as usize];
    let mut walls = Vec::new();
    for choice in [0, 9, 0] {
        d.wallpaper = choice;
        let wall = look::wallpaper_pixels(choice, w, h);
        let mut c = Canvas::new(&mut px, w, h).unwrap();
        d.render_layers(&mut c, &wall, &mut layers, true);
        let mut full = wall.clone();
        let mut c = Canvas::new(&mut full, w, h).unwrap();
        d.render_without_caret(&mut c);
        assert!(px == full, "wallpaper {choice}");
        walls.push(wall);
    }
    assert!(walls[0] != walls[1]);
}

/// The small pictures show the wallpapers they stand for, in the same order.
#[test]
fn thumbnails_match_their_wallpapers() {
    use look::{THUMB_H, THUMB_W, thumb_pixel};
    for (choice, (name, _)) in look::WALLPAPERS.iter().enumerate() {
        let (w, h) = (THUMB_W as u32, THUMB_H as u32);
        let full = look::wallpaper_pixels(choice, w, h);
        let mut off = 0u64;
        for (i, px) in full.iter().enumerate() {
            let small = thumb_pixel(choice, i % THUMB_W, i / THUMB_W);
            off += u64::from(small.g.abs_diff((px >> 8) as u8));
        }
        let mean = off / full.len() as u64;
        assert!(mean < 24, "{name}: {mean} per pixel");
    }
}

/// The search field finds apps, settings and files, does sums, and works with the mouse.
#[test]
fn search_finds_apps_settings_files_and_answers() {
    let ask = |text: &str| {
        let mut d = Desktop::new();
        assert!(d.click_tool(Tool::Search));
        for c in text.chars() {
            let key = if c == ' ' { Key::Space } else { Key::Char(c) };
            assert!(d.handle(key));
        }
        d
    };
    let mut d = ask("kal");
    assert_eq!(d.finder_results(), [finder::Found::App(AppId::Calculator)]);
    assert!(d.handle(Key::Enter));
    assert!(!d.search_open);
    assert_eq!(d.workspace().windows[0].app, AppId::Calculator);

    let mut d = ask("bak");
    assert_eq!(d.finder_results(), [finder::Found::Setting(Row::Wallpaper)]);
    let (x, y) = d.search_item_center(0).unwrap();
    assert!(d.handle_pointer(x, y));
    assert_eq!(d.workspace().windows[0].app, AppId::Settings);
    assert_eq!(ROWS[d.settings_index], Row::Wallpaper);

    // Things whose names start with the words come first.
    let d = ask("bil");
    assert_eq!(d.finder_results()[0], finder::Found::App(AppId::Images));
    assert!(d.a11y().iter().any(|l| l.contains("path=\"/Bilder\"")));

    // A sum is answered while it is typed; Enter copies the answer.
    let mut d = ask("12 * (3+4)");
    assert!(
        d.a11y()
            .iter()
            .any(|l| l == "search-answer index=0 text=\"84\"")
    );
    assert!(d.handle(Key::Enter));
    assert_eq!(d.clipboard.current(), Some("84"));

    // The shortcut opens and closes it from anywhere.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    assert!(d.handle(Key::Find));
    assert!(d.search_open);
    assert!(d.handle(Key::Find));
    assert!(!d.search_open);

    // An empty field offers the apps.
    let mut d = ask("");
    let (x, y) = d.search_app_center(1).unwrap();
    assert!(d.handle_pointer(x, y));
    assert_eq!(d.workspace().windows[0].app, AppId::ALL[1]);
}

#[test]
fn sums_are_exact_and_nonsense_has_no_answer() {
    for (text, want) in [
        ("0,1+0.2", "0,3"),
        ("2+3*4", "14"),
        ("(2+3)*4", "20"),
        ("10/4", "2,5"),
        ("1/3", "ca. 0,333333"),
        ("-5+2", "-3"),
        ("7 ÷ 2 × 2", "7"),
        ("1/3*3-1", "0"),
    ] {
        assert_eq!(finder::answer(text).as_deref(), Some(want), "{text}");
    }
    for (text, want) in [
        ("15%*200", "30"),
        ("3−1", "2"),
        ("2+2=", "4"),
        ("1000-20-30", "950"),
        ("1 000 + 5", "1005"),
        ("1/10000000", "ca. 0"),
        ("2/3", "ca. 0,666667"),
    ] {
        assert_eq!(finder::answer(text).as_deref(), Some(want), "{text}");
    }
    for text in [
        "15:30",
        "2026-12-23",
        "5/0",
        "",
        "42",
        "-7",
        "2+",
        "1/0",
        "(1+2",
        "1+2)",
        "a+b",
        "+",
        "1..2+3",
        "notater-2",
    ] {
        assert_eq!(finder::answer(text), None, "{text}");
    }
    // Neither depth nor size may break it.
    let deep = "(".repeat(5000) + "1+1";
    assert_eq!(finder::answer(&deep), None);
    let huge = ["999999999999999"; 40].join("*");
    assert_eq!(finder::answer(&huge), None);
    // Random text never panics.
    let mut seed = 7u32;
    for _ in 0..20_000 {
        let text: String = (0..12)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                b"0159+-*/(),. x"[(seed >> 16) as usize % 14] as char
            })
            .collect();
        let _ = finder::answer(&text);
    }
}

/// A row's place in the list is its number: the saved session depends on it.
#[test]
fn settings_rows_are_in_order() {
    for (i, row) in ROWS.into_iter().enumerate() {
        assert_eq!(row as usize, i);
    }
}

/// Backup, access, session and history open inside Settings, with a way back; in a narrow
/// window they are a panel that still fits the screen.
#[test]
fn settings_pages_open_in_the_window_and_go_back() {
    for tool in [Tool::Backup, Tool::Access, Tool::Session, Tool::History] {
        let mut d = Desktop::new();
        assert!(d.click_tool(tool));
        assert!(d.page_in_settings(), "{tool:?}");
        let r = d.settings_content().unwrap();
        let (x, y) = d.page_back_center().unwrap();
        assert!(inside(r, x, y), "{tool:?}");
        for slot in 0..3 {
            if let Some((x, y)) = d.page_button_center(slot) {
                assert!(inside(r, x, y), "{tool:?} button {slot}");
            }
        }
        assert!(d.handle_pointer(x, y));
        assert!(d.page_back_center().is_none());
        // The list is back: its rows answer again.
        let (x, y) = d.settings_row_center(Row::DarkTheme).unwrap();
        assert!(d.handle_pointer(x, y));
        assert_eq!(d.theme, Theme::Light);

        // Seven tiled windows leave no room in Settings.
        let mut d = Desktop::new();
        for app in [
            AppId::Files,
            AppId::Terminal,
            AppId::Editor,
            AppId::Images,
            AppId::Monitor,
            AppId::Calculator,
        ] {
            open_via_dock(&mut d, app);
        }
        d.toggle_tiling();
        assert!(d.click_tool(tool));
        assert!(!d.page_in_settings(), "{tool:?}");
        let (x, y) = d.page_back_center().unwrap();
        assert!(x > 0 && y > panel_h(1));
    }
}

/// Whatever is typed, at every screen size, nothing is drawn outside where it belongs.
#[test]
fn long_words_in_the_search_field_stay_inside() {
    for (w, h) in SIZES {
        for wide in ['W', 'm', 'Å', '1'] {
            let mut d = Desktop::new();
            d.set_viewport(w, h);
            d.toggle_search();
            for _ in 0..60 {
                let _ = d.handle(Key::Char(wide));
            }
            // The same with nothing typed: the desktop behind it is dimmed in both.
            let mut empty = Desktop::new();
            empty.set_viewport(w, h);
            empty.toggle_search();
            let before = flat(&empty, w, h);
            let after = flat(&d, w, h);
            let k = scale_for(w as u32, h as u32) as i32;
            let panel = finder::search_panel_rect((w, h), k, 80 * k);
            // The shadow reaches a little further than the panel.
            let right = panel.x + panel.w + 30 * k;
            let row = (panel.y + 30 * k) * w;
            for x in right..w {
                let i = (row + x) as usize;
                assert_eq!(before[i], after[i], "{w}x{h} {wide} at {x}");
            }
        }
    }
}

const SIZES: [(i32, i32); 7] = [
    (800, 600),
    (1024, 768),
    (1280, 800),
    (1440, 900),
    (1920, 1080),
    (2560, 1440),
    (2880, 1864),
];

fn flat(d: &Desktop, w: i32, h: i32) -> Vec<u32> {
    let mut px = vec![0x0060_7080u32; (w * h) as usize];
    let mut c = Canvas::new(&mut px, w as u32, h as u32).unwrap();
    d.render_over(&mut c);
    px
}

/// Every row of Settings and every part of its pages lies inside the window.
#[test]
fn settings_fit_their_window_at_every_size() {
    for (w, h) in SIZES {
        let mut d = Desktop::new();
        d.set_viewport(w, h);
        open_via_dock(&mut d, AppId::Settings);
        let k = d.k();
        let r = d.settings_content().unwrap();
        for i in 0..ROWS.len() {
            let row = settings_row_rect(r, i, k);
            assert!(
                row.y >= r.y && row.y + row.h <= r.y + r.h,
                "{w}x{h} row {i}"
            );
        }
        for tool in [Tool::Backup, Tool::Access, Tool::Session, Tool::History] {
            assert!(d.click_tool(tool), "{w}x{h} {tool:?}");
            assert!(d.page_in_settings(), "{w}x{h} {tool:?}");
            for at in (0..9).filter_map(|i| d.page_row_center(i)) {
                assert!(inside(r, at.0, at.1), "{w}x{h} {tool:?}");
            }
            for at in (0..9).filter_map(|i| d.page_button_center(i)) {
                assert!(inside(r, at.0, at.1), "{w}x{h} {tool:?}");
            }
            assert!(d.handle(Key::Escape));
        }
    }
}

/// A page in the Settings window leaves the rest of the desktop alone.
#[test]
fn an_open_page_does_not_catch_clicks_outside_the_window() {
    let mut d = Desktop::new();
    assert!(d.click_tool(Tool::Backup));
    open_via_dock(&mut d, AppId::Files);
    assert_eq!(d.workspace().windows.last().unwrap().app, AppId::Files);
    let mut d = Desktop::new();
    assert!(d.click_tool(Tool::Session));
    let (x, y) = d.window_control_center(1, 2).unwrap();
    assert!(d.handle_pointer(x, y));
    assert!(d.workspace().windows.is_empty());
    assert!(!d.session_open);
}

/// Words with æ, ø and å, other names for a setting, and spaces at the end all find it.
#[test]
fn search_understands_what_people_type() {
    let first = |text: &str| {
        let mut d = Desktop::new();
        d.toggle_search();
        d.search_query = String::from(text);
        d.finder_results().into_iter().next()
    };
    assert_eq!(first("økt"), Some(finder::Found::Setting(Row::Session)));
    assert_eq!(first("ØKT"), Some(finder::Found::Setting(Row::Session)));
    assert_eq!(first("backup"), Some(finder::Found::Setting(Row::Backup)));
    assert_eq!(
        first("personvern"),
        Some(finder::Found::Setting(Row::Access))
    );
    assert_eq!(
        first("notater "),
        Some(finder::Found::File(String::from("/notater.txt")))
    );
    // Choosing a setting that has a page opens the page.
    let mut d = Desktop::new();
    d.toggle_search();
    for c in "sikkerhetsk".chars() {
        let _ = d.handle(Key::Char(c));
    }
    assert!(d.handle(Key::Enter));
    assert!(d.backup_open && d.page_in_settings());
}

/// The top bar has room for all the workspaces it lets people make.
#[test]
fn workspaces_never_reach_the_clock() {
    for (w, h) in SIZES {
        let mut d = Desktop::new();
        d.set_viewport(w, h);
        for _ in 0..20 {
            d.new_workspace();
        }
        let (x, _) = d.workspace_button_center(d.workspaces.len() - 1).unwrap();
        let (plus, _) = d.new_workspace_button_center();
        let clock = clock::clock_areas(w, h)[0];
        assert!(x < clock.x && plus + 12 * d.k() <= clock.x, "{w}x{h}");
    }
}

/// The space bar arrives as its own key and must type a space where people write.
#[test]
fn the_space_bar_types_a_space() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for key in [Key::Char('a'), Key::Space, Key::Char('b')] {
        assert!(d.handle(key));
    }
    assert_eq!(d.editor_text, "a b");
    open_via_dock(&mut d, AppId::Terminal);
    for key in [Key::Char('a'), Key::Space, Key::Char('b')] {
        assert!(d.handle(key));
    }
    assert_eq!(d.term_input, "a b");
}

/// A page taller than its window scrolls to its end and no further, and what is clicked is
/// what is seen.
#[test]
fn long_pages_scroll_and_links_stay_where_they_are_seen() {
    for (w, h) in SIZES {
        let mut d = Desktop::new();
        d.set_viewport(w, h);
        open_via_dock(&mut d, AppId::Browser);
        assert!(d.browser_navigate("artikkel"));
        let (vw, vh) = d.browser_view();
        let layout = d.browser_layout(vw, d.browser_page_palette());
        assert!(layout.height > vh, "{w}x{h}");
        assert!(!d.handle(Key::Up), "already at the top");
        for _ in 0..200 {
            let _ = d.handle(Key::Down);
        }
        assert_eq!(d.browser.scroll, layout.height - vh);
        // The link at the very end can be clicked now.
        let k = d.k();
        let ws = d.workspace();
        let area = desktop_area(w, h, k);
        let r = window_content(window_rect(&ws.windows[0], 0, 1, area, k, ws.layout), k);
        let link = &layout.interactive.last().unwrap().rect;
        let x = r.x + (link.x + 3) * k;
        let y = r.y + (BROWSER_BAR + link.y + link.h / 2 - d.browser.scroll) * k;
        assert!(inside(r, x, y), "{w}x{h}");
        assert!(d.handle_pointer(x, y));
        assert_eq!(d.browser_page(), "hjem");
        assert_eq!(d.browser.scroll, 0);
        // The keyboard brings what it reaches into view.
        assert!(d.browser_navigate("artikkel"));
        assert!(d.handle(Key::Tab));
        assert!(d.browser.scroll > 0);
    }
}

/// The display service draws only what has changed. Whatever happens, the picture must be
/// the one a full drawing gives, and what is said to be untouched must be so.
fn draw_only_what_changed(mut seed: u32) {
    let (w, h) = (1024, 768);
    let mut walls: Vec<Option<Vec<u32>>> = vec![None; look::WALLPAPERS.len()];
    let mut d = demo_desktop();
    d.set_viewport(w, h);
    let mut layers = layers::Layers::default();
    let mut px = vec![0u32; (w * h) as usize];
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize % n
    };
    let keys = [
        Key::Char('b'),
        Key::Char('9'),
        Key::Char('ø'),
        Key::Space,
        Key::Backspace,
        Key::Enter,
        Key::Tab,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Escape,
        Key::Find,
    ];
    let mut parts = 0;
    let mut at = (500, 300);
    for step in 0..170 {
        let what = random(20);
        match what {
            0 => d.set_wall_seconds(step * 60),
            1 => d.open_app(AppId::ALL[random(AppId::ALL.len())]),
            2..=4 => {
                at = (random(w as usize) as i32, random(h as usize) as i32);
                let _ = d.handle_pointer(at.0, at.1);
            }
            5 => {
                // Take hold of the front window's title.
                let rects = d.window_rects((w, h), d.k());
                if let Some(&(_, r)) = rects.last() {
                    at = (r.x + r.w / 2, r.y + 8);
                    let _ = d.handle_pointer(at.0, at.1);
                }
            }
            6..=8 => {
                at = (at.0 + random(80) as i32 - 40, at.1 + random(80) as i32 - 40);
                let _ = d.drag(at.0, at.1);
            }
            9 => d.drop_window(),
            10 => d.dismiss_notifications(),
            _ => {
                let _ = d.handle(keys[random(keys.len())]);
            }
        }
        let wall = walls[d.wallpaper()]
            .get_or_insert_with(|| look::wallpaper_pixels(d.wallpaper(), w as u32, h as u32));
        let before = px.clone();
        let mut c = Canvas::new(&mut px, w as u32, h as u32).unwrap();
        let part = d.render_layers(&mut c, wall, &mut layers, true);
        let mut full = wall.clone();
        let mut c = Canvas::new(&mut full, w as u32, h as u32).unwrap();
        d.render_without_caret(&mut c);
        assert!(px == full, "step {step}, action {what}");
        if let Some(r) = part {
            parts += 1;
            for (i, (a, b)) in before.iter().zip(&px).enumerate() {
                assert!(a == b || inside(r, i as i32 % w, i as i32 / w));
            }
        }
    }
    assert!(parts > 15, "only {parts} pictures were drawn in part");
}

// Three walks, so they can run at the same time.
#[test]
fn drawing_only_what_changed_gives_the_same_picture() {
    draw_only_what_changed(7);
}

#[test]
fn drawing_only_what_changed_gives_the_same_picture_again() {
    draw_only_what_changed(2026);
}

#[test]
fn drawing_only_what_changed_gives_the_same_picture_still() {
    draw_only_what_changed(1223);
}

/// Typing in a window draws the inside of that window and nothing else.
#[test]
fn a_letter_draws_only_its_window() {
    let mut d = typing_desktop(AppId::Editor);
    let wall = look::wallpaper_pixels(0, 1280, 800);
    let mut layers = layers::Layers::default();
    let mut px = vec![0u32; 1280 * 800];
    let mut draw = |d: &Desktop| {
        let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
        d.render_layers(&mut c, &wall, &mut layers, true)
    };
    assert_eq!(draw(&d), None);
    for _ in 0..3 {
        let _ = d.handle(Key::Char('a'));
        let r = d.window_rects((1280, 800), 1)[0].1;
        assert_eq!(draw(&d), Some(r));
    }
}

/// A window follows the pointer that holds its title, and stays when it is let go.
#[test]
fn windows_are_moved_by_their_title() {
    let mut d = typing_desktop(AppId::Files);
    let place = |d: &Desktop| d.window_rects((1280, 800), 1).last().unwrap().1;
    let from = place(&d);
    let hold = (from.x + 200, from.y + 12);
    assert!(d.handle_pointer(hold.0, hold.1));
    assert!(!d.drag(hold.0, hold.1) || place(&d) == from);
    assert!(d.drag(hold.0 - 70, hold.1 + 33));
    let to = place(&d);
    assert_eq!(
        (to.x, to.y, to.w, to.h),
        (from.x - 70, from.y + 33, from.w, from.h)
    );
    // Never out of reach, whatever the pointer does.
    for (x, y) in [(-5000, -5000), (5000, 5000), (0, 799), (1279, 0)] {
        let _ = d.drag(x, y);
        let r = place(&d);
        assert!(r.x + r.w >= 120 && r.x <= 1160, "{r:?}");
        assert!(
            r.y >= 40 && r.y + TITLE_H <= dock_rect(1280, 800, 1).y,
            "{r:?}"
        );
    }
    let _ = d.drag(hold.0 - 70, hold.1 + 33);
    d.drop_window();
    assert!(!d.drag(10, 10));
    assert_eq!(place(&d), to);
    // A press inside the window or on its buttons does not take hold.
    let _ = d.handle_pointer(to.x + 200, to.y + 200);
    assert!(!d.drag(10, 10));
    // It keeps its place when another window comes and goes.
    open_via_dock(&mut d, AppId::Editor);
    d.close_active();
    assert_eq!(place(&d), to);
}

/// What lights up under the pointer is what a click there would do something with.
#[test]
fn hover_marks_what_can_be_clicked() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    let (x, y) = d.dock_button_center(AppId::Files);
    let light = d.hover(x, y).unwrap();
    assert!(inside(light.rect, x, y));
    assert_eq!(d.hover(700, 400), None);
    let _ = d.handle_pointer(x, y);
    // Nothing is laid over the three round buttons of a window.
    for slot in 0..3 {
        let (cx, cy) = d.window_control_center(1, slot).unwrap();
        assert_eq!(d.hover(cx, cy), None, "{slot}");
    }
    let (cx, cy) = d.window_control_center(1, 2).unwrap();
    let r = d.window_rects((1280, 800), 1)[0].1;
    assert_eq!(d.hover(r.x + 200, r.y + 12), None);
    // Under an open panel only the panel answers.
    d.toggle_search();
    assert_eq!(d.hover(cx, cy), None);
    assert!(d.hover(x, y).is_none());
}

/// Restoring a session keeps the screen's size, the clock, the backup and the layout.
#[test]
fn restoring_a_session_fits_the_screen_it_is_restored_on() {
    let mut d = Desktop::new();
    d.set_viewport(2560, 1440);
    d.set_wall_seconds(1_794_700_800);
    open_via_dock(&mut d, AppId::Files);
    d.toggle_tiling();
    assert!(d.create_backup());
    assert!(d.click_tool(Tool::Session));
    let (x, y) = d.session_action_center(0).unwrap();
    assert!(d.handle_pointer(x, y));
    d.toggle_tiling();
    open_via_dock(&mut d, AppId::Browser);
    assert!(d.click_tool(Tool::Session));
    let (x, y) = d.session_action_center(1).unwrap();
    assert!(d.handle_pointer(x, y));
    assert_eq!(d.viewport(), (2560, 1440));
    assert!(d.wall_time.is_some());
    assert!(d.backup_manifest_text.is_some());
    assert_eq!(d.workspace().layout, LayoutMode::Tiling);
    assert!(
        !d.workspace()
            .windows
            .iter()
            .any(|w| w.app == AppId::Browser)
    );
    // What is drawn is what can be clicked.
    let (x, y) = d.search_button_center();
    assert!(x > 2000);
    assert!(d.handle_pointer(x, y));
    assert!(d.search_open);
}

/// Long names and long details never leave their row, at any size.
#[test]
fn page_rows_keep_their_words_inside() {
    for (w, h) in SIZES {
        for (page, open) in [
            (0, Desktop::toggle_clipboard as fn(&mut Desktop)),
            (1, |d| {
                assert!(d.click_tool(Tool::Access));
            }),
        ] {
            let blank = {
                let mut d = Desktop::new();
                d.set_viewport(w, h);
                open(&mut d);
                d
            };
            let mut d = blank.clone();
            if page == 0 {
                d.clipboard.copy(&"W".repeat(300));
                d.clipboard.toggle_pin(0);
            }
            let k = d.k();
            let (a, b) = (flat(&blank, w, h), flat(&d, w, h));
            let (_, y) = d.page_row_center(0).unwrap_or((0, h / 2));
            let left = d.page_back_center().unwrap().0 - 16 * k - 24 * k;
            for x in 0..left.max(0) {
                let i = (y * w + x) as usize;
                assert_eq!(a[i], b[i], "{w}x{h} page {page} at {x}");
            }
        }
    }
    let face = style(ts::BODY, ts::WEIGHT_REGULAR, 1);
    for width in [0, 5, 40, 100, 400] {
        let short = fit(&"WÅ m".repeat(60), face, width);
        assert!(text_w(&short, face) <= width, "{width}: {short}");
    }
    assert_eq!(fit("kort", face, 400), "kort");
}

/// The clipboard's buttons answer the keyboard too.
#[test]
fn the_clipboard_works_without_a_mouse() {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    let _ = d.handle(Key::Char('a'));
    d.toggle_clipboard();
    assert!(d.handle(Key::Tab));
    assert!(d.handle(Key::Enter));
    assert_eq!(d.clipboard.current(), Some("a"));
    assert!(d.handle(Key::Right));
    assert!(d.handle(Key::Enter));
    assert_eq!(d.clipboard_len(), 0);
}

/// Panels without a window are found by name, and real names come before other words.
#[test]
fn search_opens_panels_and_ranks_names_first() {
    for (text, open) in [
        ("klipp", (|d| d.clipboard_open) as fn(&Desktop) -> bool),
        ("tids", |d| d.timetravel_open),
        ("kontroll", |d| d.control_open),
    ] {
        let mut d = Desktop::new();
        d.toggle_search();
        for c in text.chars() {
            let _ = d.handle(Key::Char(c));
        }
        assert!(d.handle(Key::Enter));
        assert!(open(&d), "{text}");
        assert!(!d.search_open);
    }
    let mut d = Desktop::new();
    d.toggle_search();
    d.search_query = String::from("b");
    assert!(
        !d.finder_results()
            .contains(&finder::Found::Setting(Row::Backup))
    );
}

/// A screen too small for anything must not hang the drawing.
#[test]
fn tiny_screens_do_not_hang() {
    for (w, h) in [(1, 1), (40, 30), (100, 80), (200, 150)] {
        let mut d = demo_desktop();
        d.set_viewport(w, h);
        d.toggle_search();
        for c in "Wm9".chars() {
            let _ = d.handle(Key::Char(c));
        }
        let _ = flat(&d, w, h);
        d.toggle_control();
        let _ = flat(&d, w, h);
    }
}

/// Long lines go on below instead of out of the window, and nothing is lost.
#[test]
fn text_wraps_at_the_window_and_keeps_every_letter() {
    let cut = |text: &str, columns| -> Vec<String> {
        let lines = crate::caret::wrapped(text, columns);
        lines
            .iter()
            .map(|&(a, b)| String::from(&text[a..b]))
            .collect()
    };
    assert_eq!(cut("", 5), [""]);
    assert_eq!(cut("abcde", 5), ["abcde"]);
    assert_eq!(cut("abcdef", 5), ["abcde", "f"]);
    assert_eq!(cut("æøå\n\nx", 2), ["æø", "å", "", "x"]);
    assert_eq!(cut("a\n", 2), ["a", ""]);
    // After a space if there is one, which stays on the line it ends.
    assert_eq!(cut("vi er inni nå", 8), ["vi er ", "inni nå"]);
    assert_eq!(cut("vi er her", 5), ["vi er ", "her"]);
    assert_eq!(cut("å blåbærsyltetøy", 6), ["å ", "blåbær", "syltet", "øy"]);
    assert_eq!(cut("ab    c", 2), ["ab ", "   ", "c"]);
    // On screen: a line three times as wide as the window marks nothing beside it.
    for (w, h) in SIZES {
        let mut d = Desktop::new();
        d.set_viewport(w, h);
        open_via_dock(&mut d, AppId::Editor);
        let before = flat(&d, w, h);
        d.editor_text = "Wå".repeat(400);
        let after = flat(&d, w, h);
        let k = d.k();
        let ws = d.workspace();
        let area = desktop_area(w, h, k);
        let r = window_rect(&ws.windows[0], 0, 1, area, k, ws.layout);
        for (i, (a, b)) in before.iter().zip(&after).enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            assert!(a == b || inside(r, x, y), "{w}x{h} at {x},{y}");
        }
    }
}

fn drawn_caret(d: &Desktop) -> Option<Rect> {
    let mut px = vec![0u32; 1280 * 800];
    let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
    d.render_without_caret(&mut c);
    d.caret().map(|caret| caret.rect)
}

fn typing_desktop(app: AppId) -> Desktop {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    open_via_dock(&mut d, app);
    d
}

/// Every letter moves the caret, the space bar too: that is how one sees that it works.
#[test]
fn the_caret_follows_every_key() {
    for app in [AppId::Editor, AppId::Terminal] {
        let mut d = typing_desktop(app);
        let mut last = drawn_caret(&d).unwrap();
        for key in [Key::Char('i'), Key::Space, Key::Char('å'), Key::Space] {
            assert!(d.handle(key));
            let now = drawn_caret(&d).unwrap();
            assert!(now.x >= last.x + 6 && now.y == last.y, "{app:?} {key:?}");
            last = now;
        }
        assert!(d.handle(Key::Backspace));
        assert!(drawn_caret(&d).unwrap().x < last.x);
    }
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    assert_eq!(drawn_caret(&d), None);
    let _ = d.handle(Key::Find);
    let empty = drawn_caret(&d).unwrap();
    let _ = d.handle(Key::Char('a'));
    let letter = drawn_caret(&d).unwrap();
    let _ = d.handle(Key::Space);
    let space = drawn_caret(&d).unwrap();
    assert!(empty.x < letter.x && letter.x + 2 < space.x);
}

/// Only the place that takes what is typed has a caret.
#[test]
fn there_is_no_caret_where_nothing_is_typed() {
    let mut d = typing_desktop(AppId::Editor);
    assert!(drawn_caret(&d).is_some());
    d.toggle_control();
    assert_eq!(drawn_caret(&d), None);
    d.toggle_control();
    open_via_dock(&mut d, AppId::Files);
    assert_eq!(drawn_caret(&d), None);
}

#[test]
fn a_click_in_the_text_moves_the_caret_there() {
    let mut d = typing_desktop(AppId::Editor);
    for ch in "en to\ntre æøå fire".chars() {
        let _ = d.handle(if ch == '\n' {
            Key::Enter
        } else {
            Key::Char(ch)
        });
    }
    let end = drawn_caret(&d).unwrap();
    // Four letters to the left, past "fire".
    let four = {
        for _ in 0..4 {
            assert!(d.handle(Key::Left));
        }
        drawn_caret(&d).unwrap()
    };
    assert!(d.handle(Key::End));
    assert_eq!(drawn_caret(&d), Some(end));
    open_via_dock(&mut d, AppId::Files);
    open_via_dock(&mut d, AppId::Editor);
    let _ = d.handle_pointer(four.x, four.y + 4);
    assert_eq!(drawn_caret(&d), Some(four));
    let _ = d.handle(Key::Char('X'));
    assert_eq!(d.editor_text, "en to\ntre æøå Xfire");
    // Up to the end of the shorter line, and back into the longer one.
    assert!(d.handle(Key::Up));
    let _ = d.handle(Key::Char('!'));
    assert_eq!(d.editor_text, "en to!\ntre æøå Xfire");
    assert!(d.handle(Key::Home));
    assert!(d.handle(Key::Delete));
    assert!(d.handle(Key::Down));
    let _ = d.handle(Key::Char('-'));
    assert_eq!(d.editor_text, "n to!\n-tre æøå Xfire");
    // Below the text is after its last letter.
    let _ = d.handle_pointer(end.x + 90, end.y + 120);
    assert!(d.handle(Key::Backspace));
    assert_eq!(d.editor_text, "n to!\n-tre æøå Xfir");
    // Undo puts the caret where the letter came back.
    assert!(d.undo());
    let _ = d.handle(Key::Char('?'));
    assert_eq!(d.editor_text, "n to!\n-tre æøå Xfire?");
    // Also when that is in the middle.
    let _ = (d.handle(Key::Home), d.handle(Key::Delete), d.undo());
    let _ = d.handle(Key::Char('*'));
    assert_eq!(d.editor_text, "n to!\n-*tre æøå Xfire?");
}

/// The caret stays in the window however long the text is, also when it is moved up, and
/// the text moves no more than it must.
#[test]
fn the_caret_stays_in_view() {
    let mut d = typing_desktop(AppId::Editor);
    for i in 0..60 {
        for c in format!("{i}").chars() {
            let _ = d.handle(Key::Char(c));
        }
        let _ = d.handle(Key::Enter);
    }
    let window = window_content(d.window_rects((1280, 800), 1)[0].1, 1);
    let bottom = drawn_caret(&d).unwrap();
    assert!(bottom.y + bottom.h <= window.y + window.h);
    let first = d.editor_first;
    let mut top = bottom.y;
    for _ in 0..60 {
        assert!(d.handle(Key::Up));
        let at = drawn_caret(&d).unwrap();
        assert!(at.y <= bottom.y && at.y >= window.y, "{at:?}");
        top = top.min(at.y);
    }
    assert!(!d.handle(Key::Up));
    assert_eq!((drawn_caret(&d).unwrap().y, d.editor_first), (top, 0));
    // Down again: nothing scrolls before the caret is at the bottom.
    for _ in 0..5 {
        assert!(d.handle(Key::Down));
    }
    assert_eq!(d.editor_first, 0);
    // A click in scrolled text leaves it where it is.
    for _ in 0..30 {
        let _ = d.handle(Key::Down);
    }
    let _ = d.handle(Key::Up);
    let scrolled = d.editor_first;
    assert!(scrolled > 0 && scrolled < first);
    let _ = d.handle_pointer(window.x + 1, window.y + 6 * 21 + 8);
    assert_eq!(d.editor_first, scrolled);
    let at = drawn_caret(&d).unwrap();
    assert!((at.y - window.y) / 21 == 6, "{at:?} in {window:?}");
    let _ = d.handle(Key::Char('X'));
    let line = format!("\nX{}\n", scrolled + 6);
    assert!(d.editor_text.contains(&line), "{line}");
}

/// End and a click to the right go to the end of the line they are on, also when the line
/// goes on below; a click goes to the nearest place between two letters.
#[test]
fn a_wrapped_line_has_its_own_end() {
    let mut d = typing_desktop(AppId::Editor);
    for _ in 0..40 {
        for key in "blåbær".chars().map(Key::Char).chain([Key::Space]) {
            let _ = d.handle(key);
        }
    }
    for _ in 0..9 {
        let _ = d.handle(Key::Up);
    }
    assert!(d.handle(Key::Home) || d.editor_at() == 0);
    let start = drawn_caret(&d).unwrap();
    assert!(d.handle(Key::End));
    let end = drawn_caret(&d).unwrap();
    assert!(end.y == start.y && end.x > start.x + 500, "{end:?}");
    assert!(!d.handle(Key::End), "a second End stays");
    let _ = d.handle_pointer(end.x + 30, end.y + 4);
    assert_eq!(drawn_caret(&d), Some(end));
    // Down keeps the column past a shorter line.
    let mut d = typing_desktop(AppId::Editor);
    for ch in "abcdefgh\nab\nabcdefgh".chars() {
        let _ = d.handle(if ch == '\n' {
            Key::Enter
        } else {
            Key::Char(ch)
        });
    }
    let end = drawn_caret(&d).unwrap();
    let _ = (d.handle(Key::Up), d.handle(Key::Up));
    assert_eq!(drawn_caret(&d).unwrap().x, end.x);
    // Letters are 8 or 9 pixels wide: a click just left of a gap goes to the gap.
    assert!(d.handle(Key::Home));
    let _ = (d.handle(Key::Right), d.handle(Key::Right));
    let gap = drawn_caret(&d).unwrap();
    for x in [gap.x - 3, gap.x + 1] {
        let _ = d.handle_pointer(x, gap.y + 4);
        assert_eq!(drawn_caret(&d), Some(gap), "at {x}");
    }
}

/// The caret is on the line of its letter: the ink before it is at the same height.
#[test]
fn the_caret_stands_beside_its_letter() {
    let mut d = typing_desktop(AppId::Editor);
    let mut px = vec![0u32; 1280 * 800];
    let mut draw = |d: &Desktop| {
        px.fill(0);
        let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
        d.render_without_caret(&mut c);
        px.clone()
    };
    let _ = d.handle(Key::Char('x'));
    let _ = d.handle(Key::Enter);
    let _ = d.handle(Key::Enter);
    let before = draw(&d);
    let _ = d.handle(Key::Char('H'));
    let after = draw(&d);
    let caret = d.caret().unwrap().rect;
    let ink: Vec<i32> = (0..before.len())
        .filter(|&i| before[i] != after[i])
        .map(|i| i as i32 / 1280)
        .collect();
    let (top, bottom) = (ink[0], ink[ink.len() - 1]);
    assert!(caret.y <= top && top < caret.y + 8, "{caret:?} {top}");
    assert!(
        bottom < caret.y + caret.h && bottom > caret.y + 9,
        "{caret:?} {bottom}"
    );
}

/// Nothing over the caret lets it shine through.
#[test]
fn a_notification_over_the_caret_hides_it() {
    let mut d = typing_desktop(AppId::Editor);
    assert!(drawn_caret(&d).is_some());
    let card = notification_rect(0, 1280, 800, 1);
    // The window under the card, with the caret in the middle of it.
    let r = d.window_rects((1280, 800), 1)[0].1;
    let _ = d.handle_pointer(r.x + 200, r.y + 10);
    let caret = drawn_caret(&d).unwrap();
    let (dx, dy) = (card.x + 40 - caret.x, card.y + 15 - caret.y);
    assert!(d.drag(r.x + 200 + dx, r.y + 10 + dy));
    d.drop_window();
    assert!(drawn_caret(&d).is_some());
    d.notify("Hei", "på deg");
    assert_eq!(drawn_caret(&d), None);
}

/// Notifications go away by themselves, and at once when they are clicked.
#[test]
fn notifications_go_away() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.notify("Første", "");
    assert!(!d.age_notifications(100));
    d.notify("Andre", "");
    assert!(!d.age_notifications(103));
    assert!(d.age_notifications(107));
    assert_eq!(d.notifications.len(), 1);
    assert!(d.age_notifications(110));
    d.notify("Første", "");
    assert!(!d.age_notifications(500));
    assert!(d.age_notifications(20), "the clock was set back");
    for name in ["a", "b", "c"] {
        d.notify(name, "");
    }
    // The newest is the lowest.
    let card = notification_rect(0, 1280, 800, 1);
    let at = (card.x + 5, card.y + 5);
    assert!(d.hover(at.0, at.1).is_some());
    assert!(d.handle_pointer(at.0, at.1));
    let left: Vec<&str> = d.notifications.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(left, ["a", "b"]);
}

/// The editor takes a real text, and says so when it is full instead of going quiet.
#[test]
fn the_editor_takes_a_long_text_and_says_when_it_is_full() {
    let mut d = typing_desktop(AppId::Editor);
    d.editor_text = "a".repeat(EDITOR_MAX - 1);
    let _ = d.handle(Key::Char('b'));
    assert_eq!(d.editor_text.len(), EDITOR_MAX);
    assert!(d.notifications.is_empty());
    let _ = d.handle(Key::Char('c'));
    let _ = d.handle(Key::Enter);
    assert_eq!(d.editor_text.len(), EDITOR_MAX);
    assert!(d.notifications.iter().any(|n| n.title == "Editor"));
    // A session keeps all of it, with every step that can be undone.
    let saved = d.to_session_text();
    let back = Desktop::restore_from_text(&saved).unwrap();
    assert_eq!(back.editor_text, d.editor_text);
}

/// Text in a web field stays in the field, the caret can be moved in it, and a click in the
/// page takes the keyboard to that window.
#[test]
fn a_web_field_is_a_text_field() {
    let mut d = typing_desktop(AppId::Browser);
    assert!(d.browser_navigate("skjema"));
    assert!(d.browser_focus_next(1));
    while d.browser_focused_is_text().is_none() {
        assert!(d.browser_focus_next(1));
    }
    let id = d.browser_focused_is_text().unwrap();
    let mut px = vec![0u32; 1280 * 800];
    let mut draw = |d: &Desktop| {
        px.fill(0);
        let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
        d.render_without_caret(&mut c);
        px.clone()
    };
    let empty = draw(&d);
    let first = d.caret().unwrap().rect;
    for ch in "Blåbærsyltetøy på skiva til frokost hver dag".chars() {
        let _ = d.handle(if ch == ' ' { Key::Space } else { Key::Char(ch) });
    }
    let full = draw(&d);
    let last = d.caret().unwrap().rect;
    assert_eq!((first.y, first.h), (last.y, last.h));
    // Everything that changed is between the first caret's place and the last one's.
    for i in (0..empty.len()).filter(|&i| empty[i] != full[i]) {
        let (x, y) = (i as i32 % 1280, i as i32 / 1280);
        assert!(x >= first.x - 4 && x <= last.x + 4, "{x},{y}");
        assert!(y >= first.y - 5 && y <= first.y + first.h + 5, "{x},{y}");
    }
    let _ = (
        d.handle(Key::Left),
        d.handle(Key::Left),
        d.handle(Key::Delete),
    );
    let _ = d.handle(Key::Char('Å'));
    assert!(d.handle(Key::Home));
    let _ = d.handle(Key::Char('>'));
    assert!(d.handle(Key::Right));
    assert!(d.handle(Key::Backspace));
    let text = String::from(d.browser.form.value(&id));
    assert_eq!(text, ">låbærsyltetøy på skiva til frokost hver dÅg");
    let _ = draw(&d);
    let field = d.caret().unwrap().rect;
    // Behind another window, but still in reach of a click.
    let r = d.window_rects((1280, 800), 1)[0].1;
    open_via_dock(&mut d, AppId::Files);
    let over = d.window_rects((1280, 800), 1).last().unwrap().1;
    let _ = d.handle_pointer(over.x + 100, over.y + 10);
    assert!(d.drag(over.x + 100 + 2000, over.y + 10));
    d.drop_window();
    let _ = d.handle_pointer(field.x, field.y + 4);
    assert_eq!(d.window_rects((1280, 800), 1).last().unwrap().1, r);
    let _ = d.handle(Key::Char('!'));
    assert_eq!(d.browser.form.value(&id).len(), text.len() + 1);
}

/// A window stays where it is when it comes to the front, floating or side by side.
#[test]
fn windows_do_not_move_when_they_are_clicked() {
    for layout in [LayoutMode::Floating, LayoutMode::Tiling] {
        let mut d = typing_desktop(AppId::Files);
        for app in [AppId::Terminal, AppId::Calculator] {
            open_via_dock(&mut d, app);
        }
        d.workspace_mut().layout = layout;
        let places = |d: &Desktop| {
            let mut at: Vec<_> = d
                .window_rects((1280, 800), 1)
                .into_iter()
                .map(|(w, r)| (w.id, r))
                .collect();
            at.sort_by_key(|(id, _)| *id);
            at
        };
        let before = places(&d);
        for app in [AppId::Files, AppId::Terminal, AppId::Files] {
            open_via_dock(&mut d, app);
            assert_eq!(places(&d), before, "{layout:?}");
        }
        // One that closes leaves its place to the next.
        d.close_active();
        open_via_dock(&mut d, AppId::Images);
        assert_eq!(places(&d).last().map(|p| p.1), before.first().map(|p| p.1));
    }
}

/// The sums on the calculator are worked out as at school.
#[test]
fn the_calculator_is_right() {
    let mut d = typing_desktop(AppId::Calculator);
    for (sum, answer) in [
        ("2+3+4", "9"),
        ("1+2*3", "7"),
        ("(1+2)*3", "9"),
        ("99999*99999", "9999800001"),
        ("10/4", "2,5"),
        ("0.1+0,2", "0,3"),
        ("1/3", "ca. 0,333333"),
        ("7", "7"),
        ("5-", "Går ikke"),
        ("1/0", "Går ikke"),
    ] {
        let _ = d.handle(Key::Escape);
        for ch in sum.chars() {
            assert!(d.handle(Key::Char(ch)), "{ch}");
        }
        assert_eq!(d.calc_result(), "0");
        let _ = d.handle(Key::Enter);
        assert_eq!(d.calc_result(), answer, "{sum}");
    }
    // A sign goes on with the answer, a digit starts again.
    let _ = d.handle(Key::Escape);
    for ch in "8/2=*3=".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    assert_eq!(
        (d.calc_expr.as_str(), d.calc_result().as_str()),
        ("4*3", "12")
    );
    let _ = d.handle(Key::Char('5'));
    assert_eq!((d.calc_expr.as_str(), d.calc_result().as_str()), ("5", "0"));
}

/// Files is used with the mouse: a click chooses, one more opens, the sidebar goes there.
#[test]
fn files_can_be_clicked() {
    let mut d = typing_desktop(AppId::Files);
    let r = window_content(d.window_rects((1280, 800), 1)[0].1, 1);
    let side = files_columns(r, 1).sidebar.unwrap();
    let row = |i| center(files_row_rect(r, i, 1));
    let place = |i| center(files_place_rect(r, i, side, 1));
    let click = |d: &mut Desktop, (x, y): (i32, i32)| {
        assert!(inside(d.hover(x, y).unwrap().rect, x, y));
        assert!(d.handle_pointer(x, y));
    };
    click(&mut d, row(1));
    assert_eq!((d.files_place, d.files_selected), (0, 1));
    click(&mut d, row(1));
    assert_eq!((d.files_place, d.files_selected), (3, 0));
    click(&mut d, row(2));
    click(&mut d, row(2));
    assert_eq!(d.image_index, 2);
    let front = |d: &Desktop| d.window_rects((1280, 800), 1).last().unwrap().0.app;
    assert_eq!(front(&d), AppId::Images);
    open_via_dock(&mut d, AppId::Files);
    click(&mut d, place(4));
    assert_eq!(d.file_entry(), None);
    let _ = (d.handle(Key::Enter), d.handle(Key::Down));
    assert!(d.handle(Key::Backspace));
    assert_eq!((d.files_place, d.files_selected), (0, 0));
    click(&mut d, row(3));
    click(&mut d, row(3));
    assert_eq!(front(&d), AppId::Editor);
}

/// However many windows are open, some of each one can be seen.
#[test]
fn no_window_hides_another_completely() {
    for (w, h) in SIZES {
        let mut d = Desktop::new();
        d.set_viewport(w, h);
        for app in AppId::ALL {
            open_via_dock(&mut d, app);
        }
        let rects = d.window_rects((w, h), d.k());
        for (i, &(win, r)) in rects.iter().enumerate() {
            let seen = (r.y..r.y + r.h).step_by(3).any(|y| {
                (r.x..r.x + r.w)
                    .step_by(3)
                    .any(|x| !rects[i + 1..].iter().any(|&(_, o)| inside(o, x, y)))
            });
            assert!(seen, "{:?} at {w}x{h}", win.app);
        }
    }
}

/// A window that is moved over the icon column takes the clicks there.
#[test]
fn a_click_does_not_go_through_a_window() {
    let mut d = typing_desktop(AppId::Editor);
    let r = d.window_rects((1280, 800), 1)[0].1;
    let _ = d.handle_pointer(r.x + 100, r.y + 10);
    assert!(d.drag(r.x + 100 - r.x, r.y + 10));
    d.drop_window();
    let (x, y) = center(column_rect(1, 1));
    assert!(inside(d.window_rects((1280, 800), 1)[0].1, x, y));
    assert_eq!(d.hover(x, y), None);
    let _ = d.handle_pointer(x, y);
    assert_eq!(d.workspace().windows.len(), 1);
}

/// The light is on exactly what the click does something with, can be seen in both themes,
/// and never falls on what lies over it.
#[test]
fn the_light_is_on_the_right_thing() {
    let mut d = typing_desktop(AppId::Calculator);
    let r = window_content(d.window_rects((1280, 800), 1)[0].1, 1);
    for (i, key) in CALC_KEYS.into_iter().enumerate() {
        let face = calc_key_rect(r, i, 1);
        let (x, y) = center(face);
        assert_eq!(d.hover(x, y).unwrap().rect, face, "{key}");
    }
    open_via_dock(&mut d, AppId::Settings);
    for row in ROWS {
        let (x, y) = d.settings_row_center(row).unwrap();
        let light = d.hover(x, y).unwrap().rect;
        assert_eq!(center(light).1, y, "{row:?}");
    }
    for theme in [Theme::Dark, Theme::Light] {
        d.theme = theme;
        let mut px = vec![0u32; 1280 * 800];
        let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
        d.render(&mut c);
        let (x, y) = d.settings_row_center(ROWS[2]).unwrap();
        let before = c.get(x, y).unwrap() & 0xff;
        d.hover(x, y).unwrap().draw(&mut c);
        let after = c.get(x, y).unwrap() & 0xff;
        assert!(before.abs_diff(after) >= 12, "{theme:?} {before} {after}");
    }
    // The calculator lies under Settings now: what is half covered stays dark.
    let front = d.window_rects((1280, 800), 1).last().unwrap().1;
    let mut lit = 0;
    for y in (0..800).step_by(5) {
        for x in (0..1280).step_by(5) {
            if let Some(light) = d.hover(x, y).filter(|_| !inside(front, x, y)) {
                assert!(!overlap(light.rect, front), "{x},{y}");
                lit += 1;
            }
        }
    }
    assert!(lit > 0);
}

/// Side by side the windows have their places: none can be dragged out of it.
#[test]
fn tiled_windows_are_not_dragged() {
    let mut d = typing_desktop(AppId::Files);
    d.workspace_mut().layout = LayoutMode::Tiling;
    let r = d.window_rects((1280, 800), 1)[0].1;
    let _ = d.handle_pointer(r.x + 100, r.y + 10);
    assert!(!d.drag(r.x + 200, r.y + 60));
    d.workspace_mut().layout = LayoutMode::Floating;
    assert_eq!(d.workspace().windows[0].moved, None);
}

/// Whatever changes in a window behind the front one is drawn, and so is what comes over
/// the windows while the search field is open.
#[test]
fn what_changes_behind_is_drawn_again() {
    let (w, h) = (1280, 800);
    let wall = look::wallpaper_pixels(0, 1280, 800);
    type Change = (AppId, fn(&mut Desktop));
    let changes: [Change; 9] = [
        (AppId::Files, |d| d.files_selected = 2),
        (AppId::Files, |d| d.files_place = 3),
        (AppId::Terminal, |d| d.term_input.push('x')),
        (AppId::Editor, |d| d.editor_text.push('x')),
        (AppId::Images, |d| d.image_index = 1),
        (AppId::Monitor, |d| d.input_events += 1),
        (AppId::Calculator, |d| d.calc_expr.push('5')),
        (AppId::Settings, |d| d.settings_index = 4),
        (AppId::Browser, |d| d.browser.scroll = 40),
    ];
    for (i, (app, change)) in changes.into_iter().enumerate() {
        for search in [false, true] {
            let mut d = typing_desktop(app);
            d.workspace_mut().layout = LayoutMode::Tiling;
            open_via_dock(
                &mut d,
                if app == AppId::Files {
                    AppId::Images
                } else {
                    AppId::Files
                },
            );
            if search {
                d.toggle_search();
            }
            let mut layers = layers::Layers::default();
            let mut px = wall.clone();
            let mut draw = |d: &Desktop| {
                let mut c = Canvas::new(&mut px, w, h).unwrap();
                d.render_layers(&mut c, &wall, &mut layers, true);
                px.clone()
            };
            let before = draw(&d);
            change(&mut d);
            let after = draw(&d);
            assert!(before != after, "change {i}, search {search}");
            d.notify("Hei", "på deg");
            assert!(after != draw(&d), "notification, search {search}");
        }
    }
}

/// A click in a web field puts the caret where it was, also when the text has slid.
#[test]
fn a_click_in_a_web_field_moves_the_caret() {
    let mut d = typing_desktop(AppId::Browser);
    assert!(d.browser_navigate("skjema"));
    while d.browser_focused_is_text().is_none() {
        assert!(d.browser_focus_next(1));
    }
    let id = d.browser_focused_is_text().unwrap();
    let caret = |d: &Desktop| drawn_caret(d).unwrap();
    for (text, back) in [("abcdefghij", 4), (&"blåbær".repeat(12), 9)] {
        let _ = d.handle(Key::End);
        while !d.browser.form.value(&id).is_empty() {
            let _ = d.handle(Key::Backspace);
        }
        for ch in text.chars() {
            let _ = d.handle(Key::Char(ch));
        }
        let end = caret(&d);
        let width = text_w(
            "j",
            FontStyle {
                size: 15,
                weight: 400,
                tracking: 0,
            },
        )
        .max(4);
        let _ = d.handle_pointer(end.x - back * width, end.y + 4);
        let at = d.browser.form.caret(&id);
        assert!(at > 0 && at < text.len(), "{at} in {text}");
        let there = caret(&d);
        assert!(
            (there.x - (end.x - back * width)).abs() < 12,
            "{there:?} {end:?}"
        );
        let _ = d.handle(Key::Char('X'));
        assert_eq!(d.browser.form.value(&id).find('X'), Some(at));
    }
}

#[test]
fn a_hosted_app_gets_its_window_and_what_is_done_in_it() {
    use crate::hosted::{AppEvent, AppPointer, body};
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    assert!(d.app_events().is_empty());
    d.open_app(AppId::Calculator);
    let events = d.app_events();
    assert_eq!(events[0], AppEvent::Open(AppId::Calculator));
    let AppEvent::Size { w, h, k: 1, .. } = events[1] else {
        panic!("{events:?}");
    };
    assert!(w > 100 && h > 100);
    // The window takes the size the app asks for.
    d.set_app_size(AppId::Calculator, 300, 400);
    let events = d.app_events();
    assert!(
        matches!(
            events[..],
            [AppEvent::Size {
                w: 300,
                h: 399 | 400,
                ..
            }]
        ),
        "{events:?}"
    );
    let rects = d.window_rects((1280, 800), 1);
    let inside_it = body(rects[0].1, 1);
    let at = (inside_it.x + 10, inside_it.y + 20);
    assert!(d.handle_pointer(at.0, at.1));
    d.drag(at.0 + 5, at.1);
    d.move_over_apps(at.0 + 5, at.1);
    d.move_over_apps(at.0 + 7, at.1);
    d.app_release((at.0 + 7, at.1));
    let pointer = |what, x, y| AppEvent::Pointer {
        app: AppId::Calculator,
        what,
        x,
        y,
    };
    assert_eq!(
        d.app_events(),
        [
            pointer(AppPointer::Down, 10, 20),
            pointer(AppPointer::Move, 17, 20),
            pointer(AppPointer::Up, 17, 20),
        ]
    );
    // Keys go to it, and the desktop's own calculator hears nothing.
    d.handle(Key::Char('7'));
    d.set_held_keys(true, true);
    d.handle(Key::Left);
    d.set_held_keys(false, false);
    // Tab is the app's too: a name is completed with it, and buttons are gone between.
    d.handle(Key::Tab);
    let tab = AppEvent::Key {
        app: AppId::Calculator,
        key: Key::Tab,
        shift: false,
        ctrl: false,
    };
    let key = |key, held| AppEvent::Key {
        app: AppId::Calculator,
        key,
        shift: held,
        ctrl: held,
    };
    assert_eq!(
        d.app_events(),
        [key(Key::Char('7'), false), key(Key::Left, true), tab]
    );
    assert_eq!(d.calc_expr, "");
    // Its picture shows in the window, and only while there is one.
    let mut before = vec![0u32; 1280 * 800];
    d.render(&mut Canvas::new(&mut before, 1280, 800).unwrap());
    let (w, h) = (inside_it.w, inside_it.h);
    let red = vec![0x00ff_0000u32; (w * h) as usize];
    assert!(d.set_app_picture(AppId::Calculator, w, h, &red));
    let mut after = vec![0u32; 1280 * 800];
    d.render(&mut Canvas::new(&mut after, 1280, 800).unwrap());
    let px = |p: &[u32], x: i32, y: i32| p[(y * 1280 + x) as usize];
    assert_eq!(px(&after, at.0, at.1), 0x00ff_0000);
    assert_ne!(px(&before, at.0, at.1), 0x00ff_0000);
    // The corner of the window stays round.
    assert_ne!(px(&after, inside_it.x, inside_it.y + h - 1), 0x00ff_0000);
    d.close_active();
    assert_eq!(d.app_events(), [AppEvent::Close(AppId::Calculator)]);
    assert!(!d.set_app_picture(AppId::Calculator, w, h, &red));
    // A process that dies takes its window with it.
    d.open_app(AppId::Calculator);
    d.app_events();
    d.app_ended(AppId::Calculator);
    assert!(d.workspace().windows.is_empty());
}

#[test]
fn keys_do_not_reach_a_minimized_window() {
    let mut d = Desktop::new();
    d.open_app(AppId::Editor);
    d.handle(Key::Char('a'));
    d.toggle_minimize_active();
    let before = d.editor_text.clone();
    d.handle(Key::Char('b'));
    d.handle(Key::Enter);
    assert_eq!(d.editor_text, before);
}

#[test]
fn the_caret_stays_when_the_window_lies_over_the_dock() {
    use crate::layers::Layers;
    let (w, h) = (1280, 800);
    let mut d = Desktop::new();
    d.set_viewport(w, h);
    d.open_app(AppId::Editor);
    d.handle(Key::Char('H'));
    let wall = vec![0x0030_3840u32; (w * h) as usize];
    let mut px = wall.clone();
    let mut layers = Layers::default();
    let id = d.workspace().active.unwrap();
    let (x, y) = d.window_control_center(id, 2).unwrap();
    let mut draw = |d: &Desktop| {
        let mut c = Canvas::new(&mut px, w as u32, h as u32).unwrap();
        d.render_layers(&mut c, &wall, &mut layers, true);
        d.caret().map(|c| c.rect)
    };
    assert!(draw(&d).is_some());
    d.handle_pointer(x - 300, y);
    d.drag(x - 300, y + 140);
    draw(&d);
    d.drop_window();
    let first = draw(&d);
    assert!(first.is_some());
    // A second picture with nothing new is made from what was kept.
    assert_eq!(draw(&d), first);
    d.handle_pointer(x - 300, y + 300);
    assert_eq!(draw(&d), first);
}

#[test]
fn many_tiled_windows_stay_on_the_screen_without_overlapping() {
    for (w, h) in [(1280, 800), (1920, 1080), (1024, 768)] {
        let mut d = Desktop::new();
        d.set_viewport(w, h);
        for app in AppId::ALL {
            d.open_app(app);
        }
        d.toggle_tiling();
        let k = d.k();
        let area = desktop_area(w, h, k);
        let rects = d.window_rects((w, h), k);
        assert_eq!(rects.len(), 8);
        for (i, (_, a)) in rects.iter().enumerate() {
            assert!(
                a.x >= area.x && a.x + a.w <= area.x + area.w,
                "{w}x{h}: {a:?}"
            );
            assert!(
                a.y >= area.y && a.y + a.h <= area.y + area.h,
                "{w}x{h}: {a:?}"
            );
            assert!(a.w >= 200 * k && a.h >= 150 * k, "{w}x{h}: {a:?}");
            for (_, b) in &rects[i + 1..] {
                let apart = a.x + a.w <= b.x || b.x + b.w <= a.x;
                let below = a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart || below, "{w}x{h}: {a:?} and {b:?}");
            }
        }
    }
}

#[test]
fn the_keyboard_shows_where_it_is_on_a_page() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.open_app(AppId::Browser);
    let draw = |d: &Desktop| {
        let mut px = vec![0u32; 1280 * 800];
        d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
        px
    };
    let before = draw(&d);
    d.handle(Key::Tab);
    let first = draw(&d);
    let gold = |px: &[u32]| {
        let signal = d.theme.appearance().palette().signal;
        let value = zelqa_gfx::rgb(signal);
        px.iter().filter(|&&p| p == value).count()
    };
    assert!(gold(&first) > gold(&before) + 50, "{}", gold(&first));
    // The ring goes along with the focus.
    d.handle(Key::Tab);
    assert_ne!(draw(&d), first);
}

#[test]
fn norway_is_an_hour_ahead_and_two_in_summer() {
    use crate::clock::norwegian_time;
    let ahead = |utc: u64| norwegian_time(utc) - utc;
    // 15 November 2026 00:12 UTC and 1 July 2026.
    assert_eq!(ahead(1_794_701_520), 3600);
    assert_eq!(ahead(1_782_864_000), 7200);
    // The changes of 2026 (29 March, 25 October) and 2027 (28 March, 31 October).
    for (spring, autumn) in [
        (1_774_746_000, 1_792_890_000),
        (1_806_195_600, 1_824_944_400),
    ] {
        assert_eq!(ahead(spring - 1), 3600);
        assert_eq!(ahead(spring), 7200);
        assert_eq!(ahead(autumn - 1), 7200);
        assert_eq!(ahead(autumn), 3600);
    }
    // New Year's Eve falls in the old year and the new one in turn.
    for utc in [1_798_761_599, 1_798_761_600, 1_709_164_800] {
        assert_eq!(ahead(utc), 3600);
    }
}

#[test]
fn a_hosted_app_cannot_be_given_impossible_sizes_or_pictures() {
    use crate::hosted::{AppEvent, AppPointer};
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    d.open_app(AppId::Calculator);
    d.app_events();
    d.set_app_size(AppId::Calculator, i32::MAX, -5);
    let events = d.app_events();
    let sized = events.iter().find_map(|e| match *e {
        AppEvent::Size { w, h, .. } => Some((w, h)),
        _ => None,
    });
    let (w, h) = sized.expect("a size");
    assert!(w > 0 && w <= 1280 && h >= 80, "{w}x{h}");
    // Fewer pixels than the size says are not taken.
    assert!(!d.set_app_picture(AppId::Calculator, w, h, &[0; 10]));
    assert!(!d.set_app_picture(AppId::Calculator, -1, h, &[0; 10]));
    // Leaving the window is told as leaving, and nothing is heard under an open panel.
    let r = d.window_rects((1280, 800), 1)[0].1;
    let inside_it = (r.x + 20, r.y + 80);
    d.move_over_apps(inside_it.0, inside_it.1);
    d.move_over_apps(1, 500);
    let events = d.app_events();
    assert!(
        matches!(
            events.last(),
            Some(AppEvent::Pointer {
                what: AppPointer::Leave,
                ..
            })
        ),
        "{events:?}"
    );
    d.toggle_control();
    d.move_over_apps(inside_it.0, inside_it.1);
    assert!(d.app_events().is_empty());
    d.toggle_control();
    // The app is told the appearance, and again when it changes.
    let dark = |events: &[AppEvent]| {
        events.iter().find_map(|e| match *e {
            AppEvent::Size { dark, .. } => Some(dark),
            _ => None,
        })
    };
    let was = d.theme;
    d.theme = was.toggled();
    assert_eq!(dark(&d.app_events()), Some(was.toggled() == Theme::Dark));
}

#[test]
fn the_desktop_lights_nothing_inside_a_hosted_app() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    d.open_app(AppId::Calculator);
    d.app_events();
    let r = d.window_rects((1280, 800), 1)[0].1;
    for y in (r.y + 45..r.y + r.h - 4).step_by(7) {
        for x in (r.x + 4..r.x + r.w - 4).step_by(7) {
            assert!(d.hover(x, y).is_none(), "{x},{y}");
        }
    }
}

#[test]
fn after_the_button_is_up_the_pointer_no_longer_belongs_to_the_app() {
    use crate::hosted::AppEvent;
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    d.open_app(AppId::Calculator);
    d.app_events();
    let r = d.window_rects((1280, 800), 1)[0].1;
    d.handle_pointer(r.x + 20, r.y + 80);
    d.app_release((r.x + 20, r.y + 80));
    d.app_events();
    // Far outside the window: the app hears that the pointer left, and nothing more.
    d.move_over_apps(5, 500);
    d.move_over_apps(8, 500);
    let events = d.app_events();
    assert!(events.len() <= 1, "{events:?}");
    assert!(
        !events.iter().any(|e| matches!(
            e,
            AppEvent::Pointer {
                what: crate::hosted::AppPointer::Move,
                ..
            }
        )),
        "{events:?}"
    );
}

#[test]
fn an_app_that_ends_leaves_no_picture_behind() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    d.open_app(AppId::Calculator);
    d.app_events();
    let r = d.window_rects((1280, 800), 1)[0].1;
    let (w, h) = (r.w - 2, r.h - 43);
    let red = vec![0x00ff_0000u32; (w * h) as usize];
    assert!(d.set_app_picture(AppId::Calculator, w, h, &red));
    d.app_ended(AppId::Calculator);
    d.open_app(AppId::Calculator);
    let mut px = vec![0u32; 1280 * 800];
    d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
    assert!(!px.contains(&0x00ff_0000));
}

#[test]
fn a_window_larger_than_its_picture_is_plain_below_it() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    d.open_app(AppId::Calculator);
    d.app_events();
    let r = d.window_rects((1280, 800), 1)[0].1;
    let (w, h) = (r.w - 2, r.h - 43);
    let red = vec![0x00ff_0000u32; (w * (h - 40)) as usize];
    assert!(d.set_app_picture(AppId::Calculator, w, h - 40, &red));
    let mut px = vec![0u32; 1280 * 800];
    d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
    let at = |x: i32, y: i32| px[(y * 1280 + x) as usize];
    let surface = zelqa_gfx::rgb(d.theme.appearance().palette().surface);
    assert_eq!(at(r.x + w / 2, r.y + 42 + h - 20), surface);
    assert_eq!(at(r.x + w / 2, r.y + 80), 0x00ff_0000);
}

#[test]
fn ctrl_shift_escape_asks_for_the_app_to_be_stopped() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    d.open_app(AppId::Calculator);
    d.app_events();
    let keys = |d: &mut Desktop, shift, ctrl| {
        d.set_held_keys(shift, ctrl);
        d.handle(Key::Escape);
        d.app_events()
    };
    for (shift, ctrl) in [(false, false), (true, false), (false, true)] {
        let events = keys(&mut d, shift, ctrl);
        assert!(
            matches!(events[..], [AppEvent::Key { .. }]),
            "{shift} {ctrl}: {events:?}"
        );
    }
    assert_eq!(
        keys(&mut d, true, true),
        [AppEvent::ForceQuit(AppId::Calculator)]
    );
    // The window stays until the process is heard to have ended.
    assert_eq!(d.window_rects((1280, 800), 1).len(), 1);
}

#[test]
fn ctrl_alt_arrows_move_between_workspaces_and_show_them_all() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.new_workspace();
    d.new_workspace();
    d.switch_workspace(0);
    let press = |d: &mut Desktop, key, ctrl, alt| {
        d.set_held_keys(false, ctrl);
        d.set_held_alt(alt);
        d.handle(key);
        (d.current, d.overview_open())
    };
    assert_eq!(press(&mut d, Key::Right, true, true), (1, false));
    assert_eq!(press(&mut d, Key::Right, true, true), (2, false));
    // There is no fourth, and none before the first.
    assert_eq!(press(&mut d, Key::Right, true, true), (2, false));
    assert_eq!(press(&mut d, Key::Left, true, true), (1, false));
    assert_eq!(press(&mut d, Key::Left, true, true), (0, false));
    assert_eq!(press(&mut d, Key::Left, true, true), (0, false));
    // Without both keys the arrows are the app's.
    assert_eq!(press(&mut d, Key::Right, true, false), (0, false));
    assert_eq!(press(&mut d, Key::Right, false, true), (0, false));
    assert_eq!(press(&mut d, Key::Up, true, true), (0, true));
    assert_eq!(press(&mut d, Key::Down, true, true), (0, false));
    assert_eq!(press(&mut d, Key::Up, true, true), (0, true));
    assert_eq!(press(&mut d, Key::Escape, false, false), (0, false));
}

#[test]
fn a_click_on_a_card_of_the_overview_goes_to_that_workspace() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.new_workspace();
    d.new_workspace();
    d.open_app(AppId::Settings);
    d.switch_workspace(0);
    let plain = {
        let mut px = vec![0u32; 1280 * 800];
        d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
        px
    };
    d.toggle_overview();
    let mut px = vec![0u32; 1280 * 800];
    d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
    assert_ne!(px, plain);
    let card = d.overview_card(2).expect("a third card");
    assert!(d.overview_card(3).is_none());
    d.handle_pointer(card.x + card.w / 2, card.y + card.h / 2);
    assert_eq!((d.current, d.overview_open()), (2, false));
    // Beside the cards puts it away and stays.
    d.toggle_overview();
    d.handle_pointer(5, 700);
    assert_eq!((d.current, d.overview_open()), (2, false));
}

#[test]
fn the_wheel_goes_to_the_app_under_the_pointer() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Files);
    d.open_app(AppId::Files);
    d.app_events();
    let r = d.window_rects((1280, 800), 1)[0].1;
    let at = (r.x + 40, r.y + 100);
    d.wheel(at.0, at.1, -2);
    let events = d.app_events();
    let [AppEvent::Wheel { app, dy, .. }] = events[..] else {
        panic!("{events:?}");
    };
    // Towards the user goes down.
    assert_eq!((app, dy), (AppId::Files, 96));
    d.wheel(5, 700, -2);
    assert!(d.app_events().is_empty());
    d.toggle_overview();
    d.wheel(at.0, at.1, -2);
    assert!(d.app_events().is_empty());
}

/// Two workspaces, Files hosted in the first, which is shown.
fn two_spaces() -> Desktop {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Files);
    d.open_app(AppId::Files);
    d.new_workspace();
    d.switch_workspace(0);
    d.app_events();
    d
}

#[test]
fn nothing_typed_or_pointed_gets_behind_the_overview() {
    let mut d = two_spaces();
    let r = d.window_rects((1280, 800), 1)[0].1;
    d.toggle_overview();
    for key in [
        Key::Char('x'),
        Key::Backspace,
        Key::Tab,
        Key::Delete,
        Key::Up,
    ] {
        d.handle(key);
        assert!(d.app_events().is_empty(), "{key:?}");
        assert!(d.overview_open(), "{key:?}");
    }
    // Over where the window is, between the cards.
    d.move_over_apps(r.x + r.w / 2, r.y + 8);
    d.wheel(r.x + r.w / 2, r.y + 60, -1);
    assert!(d.app_events().is_empty());
    // Arrows choose, Enter goes there.
    d.handle(Key::Right);
    assert_eq!((d.current, d.overview_open()), (1, true));
    d.handle(Key::Left);
    d.handle(Key::Right);
    d.handle(Key::Enter);
    assert_eq!((d.current, d.overview_open()), (1, false));
}

#[test]
fn the_top_bar_answers_above_the_overview_and_panels_close_it() {
    let mut d = two_spaces();
    d.toggle_overview();
    let (x, y) = d.workspace_button_center(1).expect("a second button");
    d.handle_pointer(x, y);
    assert_eq!((d.current, d.overview_open()), (1, true));
    let (x, y) = d.search_button_center();
    d.handle_pointer(x, y);
    assert!(d.search_open && !d.overview_open());
    d.toggle_overview();
    d.toggle_control();
    assert!(!d.overview_open());
}

#[test]
fn the_cards_light_up_and_the_caret_does_not_show_through() {
    let mut d = two_spaces();
    d.open_app(AppId::Editor);
    let mut px = vec![0u32; 1280 * 800];
    d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
    assert!(d.caret().is_some());
    d.toggle_overview();
    d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
    assert!(d.caret().is_none());
    let card = d.overview_card(1).expect("a card");
    let light = d.hover(card.x + 20, card.y + 20).expect("lit");
    assert_eq!(light.rect, card);
    assert!(d.hover(5, 790).is_none());
    // What is drawn when the desktop is kept in layers is the same picture.
    let wallpaper = vec![0u32; 1280 * 800];
    let mut layers = crate::layers::Layers::default();
    let mut shut = vec![0u32; 1280 * 800];
    d.render_layers(
        &mut Canvas::new(&mut shut, 1280, 800).unwrap(),
        &wallpaper,
        &mut layers,
        true,
    );
    d.overview_open = false;
    let mut open = vec![0u32; 1280 * 800];
    d.render_layers(
        &mut Canvas::new(&mut open, 1280, 800).unwrap(),
        &wallpaper,
        &mut layers,
        true,
    );
    assert_ne!(shut, open);
}

#[test]
fn the_wheel_is_told_from_the_corner_of_the_window_and_stops_at_panels() {
    let mut d = two_spaces();
    let r = d.window_rects((1280, 800), 1)[0].1;
    d.wheel(r.x + 41, r.y + 142, 1);
    let events = d.app_events();
    let [AppEvent::Wheel { x, y, dy, .. }] = events[..] else {
        panic!("{events:?}");
    };
    let body = crate::hosted::body(r, 1);
    assert_eq!((x, y, dy), (r.x + 41 - body.x, r.y + 142 - body.y, -48));
    assert!(x < 41 && y < 142 - 30, "{x} {y}");
    for open in [
        Desktop::toggle_control as fn(&mut Desktop),
        |d| {
            d.toggle_search();
        },
        Desktop::toggle_backup,
    ] {
        let mut d = two_spaces();
        open(&mut d);
        d.app_events();
        d.wheel(r.x + 41, r.y + 142, 1);
        assert!(d.app_events().is_empty());
    }
}

#[test]
fn the_settings_app_changes_the_smaller_choices_and_undo_takes_them_back() {
    use zelqa_window::setting as s;
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.set_wall_seconds(1_766_490_000);
    let plain = d.frame_digest();
    let usual = d.app_settings();
    for (key, value) in [
        (s::CLOCK, 0),
        (s::ICONS, 0),
        (s::HOUR12, 1),
        (s::DATE, 0),
        (s::SPEED, 2),
        (s::NATURAL, 1),
        (s::USER, 6),
    ] {
        let before = d.frame_digest();
        assert!(d.set_app_setting(key, value), "{key}");
        assert_eq!(d.app_settings()[usize::from(key)], value, "{key}");
        // What is seen on the desktop changes at once; the rest does not show there.
        let seen = key <= s::DATE;
        assert_eq!(d.frame_digest() != before, seen, "{key}");
        assert!(!d.set_app_setting(key, value), "the same again");
    }
    assert_eq!(d.undo_depth(), 7);
    // Values that are none of the setting's do nothing.
    for (key, value) in [
        (s::CLOCK, 2),
        (s::SPEED, 3),
        (s::USER, 7),
        (99, 1),
        (s::WIDTH, 1),
    ] {
        assert!(!d.set_app_setting(key, value), "{key} {value}");
    }
    let restored = Desktop::restore_from_text(&d.to_session_text()).expect("session");
    assert_eq!(restored.app_settings()[9..16], d.app_settings()[9..16]);
    for _ in 0..7 {
        assert!(d.undo());
    }
    assert_eq!(d.app_settings(), usual);
    // Undo says so in a notice; the desktop under it is as it was.
    d.notifications.clear();
    assert_eq!(d.frame_digest(), plain);
}

#[test]
fn hidden_icons_take_no_clicks() {
    use zelqa_window::setting as s;
    let (x, y) = (56, 100);
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    assert!(d.handle_pointer(x, y), "an icon is there");
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    assert!(d.set_app_setting(s::ICONS, 0));
    assert!(!d.handle_pointer(x, y));
    assert!(d.workspace().windows.is_empty());
}

#[test]
fn the_pointer_takes_the_chosen_arrow_and_size() {
    use zelqa_window::setting as s;
    let drawn = |d: &Desktop| {
        let mut px = vec![0u32; 64 * 64];
        let mut c = Canvas::new(&mut px, 64, 64).unwrap();
        draw_pointer_as(&mut c, 2, 2, d.pointer_look());
        px
    };
    let reach = |px: &[u32]| (0..64 * 64).filter(|&i| px[i] != 0).map(|i| i / 64).max();
    let mut d = Desktop::new();
    let plain = drawn(&d);
    let mut usual = vec![0u32; 64 * 64];
    let mut c = Canvas::new(&mut usual, 64, 64).unwrap();
    draw_pointer(&mut c, 2, 2);
    assert!(plain == usual, "as it has always been");
    assert!(d.set_app_setting(s::ARROW, 1));
    assert!(drawn(&d) != plain);
    let mut low = reach(&drawn(&d)).unwrap();
    for size in [1, 2] {
        assert!(d.set_app_setting(s::ARROW_SIZE, size));
        let now = reach(&drawn(&d)).unwrap();
        assert!(now > low, "{size}: {now} {low}");
        low = now;
        // All of it lies in what is put back when it moves.
        let r = pointer_rect(64, 64, 2, 2);
        assert!(low < (r.y + r.h) as usize);
    }
}

#[test]
fn a_doubled_desktop_has_a_doubled_pointer() {
    use zelqa_window::setting as s;
    let drawn = |d: &Desktop| {
        let mut px = vec![0u32; 96 * 96];
        let mut c = Canvas::new(&mut px, 96, 96).unwrap();
        draw_pointer_as(&mut c, 2, 2, d.pointer_look());
        (0..96 * 96).filter(|&i| px[i] != 0).map(|i| i / 96).max()
    };
    let mut d = Desktop::new();
    d.set_viewport(1920, 1080);
    assert!(d.set_app_setting(s::SCALE, 1));
    let plain = drawn(&d).unwrap();
    assert!(d.set_app_setting(s::SCALE, 2));
    let doubled = drawn(&d).unwrap();
    assert!(doubled > plain + plain / 2, "{plain} {doubled}");
    let r = pointer_rect(1920, 1080, 2, 2);
    assert!(doubled < (r.y + r.h) as usize);
}

#[test]
fn a_new_window_fades_in_unless_animations_are_off() {
    use crate::fade::{FADE_NS, Fade};
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    let seen = d.newest_window();
    assert_eq!(d.window_to_fade(seen), None, "nothing has been opened");
    d.open_app(AppId::Editor);
    let r = d.window_to_fade(seen).expect("the new window");
    assert!(r.w > 300 && r.h > 200);
    // Once seen it is not faded again.
    assert_eq!(d.window_to_fade(d.newest_window()), None);
    assert!(d.set_app_setting(zelqa_window::setting::MOTION, 0));
    assert_eq!(d.window_to_fade(seen), None);

    let area = zelqa_gfx::Rect::new(1, 1, 2, 2);
    let scene = vec![0x0000_0000u32; 16];
    let fade = Fade::new(&scene, 4, area, 1000);
    let scene = vec![0x00ff_ffffu32; 16];
    let at = |t: u64| {
        let mut back = vec![0x0012_3456u32; 16];
        let done = fade.draw(&mut back, &scene, 4, 1000 + t);
        assert_eq!(back[0], 0x0012_3456, "nothing outside it is touched");
        (back[5], done)
    };
    assert_eq!(at(0), (0x0000_0000, false));
    let (half, done) = at(FADE_NS / 2);
    assert!((half & 0xff) > 100 && (half & 0xff) < 155 && !done);
    assert_eq!(at(FADE_NS), (0x00ff_ffff, true));
    assert_eq!(at(10 * FADE_NS), (0x00ff_ffff, true));
}

#[test]
fn the_choices_are_kept_as_text_and_taken_back() {
    use zelqa_window::setting as s;
    let mut d = Desktop::new();
    d.set_viewport(1920, 1080);
    let ordinary = d.kept_settings();
    for (key, value) in [
        (s::DARK, 0),
        (s::MOTION, 0),
        (s::TILING, 1),
        (s::NOTICES, 0),
        (s::WALLPAPER, 3),
        (s::CLOCK, 0),
        (s::ICONS, 0),
        (s::HOUR12, 1),
        (s::DATE, 0),
        (s::SPEED, 2),
        (s::NATURAL, 1),
        (s::USER, 4),
        (s::ARROW, 1),
        (s::ARROW_SIZE, 2),
        (s::SCALE, 2),
        (s::LAYOUT, 1),
        (s::CONTRAST, 1),
        (s::VOLUME, 30),
        (s::START_SOUND, 0),
        (s::NOTICE_SOUND, 0),
        (s::WIFI_ON, 0),
    ] {
        assert!(d.set_app_setting(key, value), "{key}");
    }
    let chosen = d.kept_settings();
    // Every one of them is in the text, and none is as it was.
    for (before, after) in ordinary.lines().zip(chosen.lines()) {
        assert_ne!(before, after);
    }
    assert_eq!(chosen.lines().count(), 21);
    let mut after = Desktop::new();
    after.set_viewport(1920, 1080);
    after.take_kept_settings(&chosen);
    assert_eq!(after.kept_settings(), chosen);
    // What is not a choice, or no value of one, changes nothing.
    after.take_kept_settings("x\nside=3\nbakgrunn=999\nmørk=ja\nminne=1\n");
    assert_eq!(after.kept_settings(), chosen);
}

#[test]
fn only_the_settings_app_changes_settings() {
    use zelqa_window::setting as s;
    let mut d = Desktop::new();
    for app in AppId::ALL {
        if app != AppId::Settings {
            assert!(!d.set_app_setting_from(app, s::DARK, 0), "{app:?}");
            assert!(!d.set_app_setting_from(app, s::OPEN, 2), "{app:?}");
        }
    }
    assert_eq!(d.theme, Theme::Dark);
    assert!(!d.access_open);
    assert!(d.set_app_setting_from(AppId::Settings, s::DARK, 0));
    assert_eq!(d.theme, Theme::Light);
}

#[test]
fn a_search_for_a_setting_asks_the_app_for_its_page() {
    use zelqa_window::setting as s;
    let page = |d: &Desktop| d.app_settings()[usize::from(s::PAGE)];
    let mut d = Desktop::new();
    // The app has gone to the mouse page by itself.
    assert_eq!(page(&d), 2, "appearance, not one of the radios");
    d.set_app_setting(s::PAGE, 7);
    assert_eq!(page(&d), 7);
    d.set_app_setting(s::PAGE, 99);
    assert_eq!(page(&d), 7);
    assert!(d.click_tool(Tool::Search));
    for c in "bak".chars() {
        assert!(d.handle(Key::Char(c)));
    }
    assert!(d.handle(Key::Enter));
    assert_eq!(page(&d), 3);
}

#[test]
fn pointer_speed_keeps_what_a_slow_pointer_has_not_moved() {
    use hosted::scaled_motion;
    let gone = |speed: u32, moves: &[i16]| {
        let mut rest = 0;
        moves
            .iter()
            .map(|&d| scaled_motion(speed, d, &mut rest))
            .sum::<i16>()
    };
    assert_eq!(gone(0, &[1; 10]), 5);
    assert_eq!(gone(0, &[-1; 10]), -5);
    assert_eq!(gone(0, &[3, -3, 8]), 4);
    assert_eq!(gone(1, &[1, 2, -7]), -4);
    assert_eq!(gone(2, &[1, 2, -7]), -8);
    assert_eq!(gone(2, &[i16::MAX]), i16::MAX);
}

/// Screens people have, from an old small one to 5K, wide ones and ones on their side.
const SCREENS: [(i32, i32); 20] = [
    (640, 480),
    (800, 600),
    (1024, 600),
    (1024, 768),
    (1280, 720),
    (1280, 800),
    (1366, 768),
    (1440, 900),
    (1600, 900),
    (1680, 1050),
    (1920, 1080),
    (1920, 1200),
    (2560, 1080),
    (2560, 1440),
    (2880, 1864),
    (3440, 1440),
    (3840, 2160),
    (5120, 2880),
    (800, 1280),
    (1080, 1920),
];

#[test]
fn nothing_leaves_any_screen() {
    let mut wrong = Vec::new();
    for (w, h) in SCREENS {
        let screen = Rect::new(0, 0, w, h);
        let within = |r: Rect| {
            r.w > 0
                && r.h > 0
                && r.x >= screen.x
                && r.y >= screen.y
                && r.x + r.w <= screen.w
                && r.y + r.h <= screen.h
        };
        for tiled in [false, true] {
            let mut d = Desktop::new();
            d.set_viewport(w, h);
            let k = d.k();
            for app in AppId::ALL {
                d.open_app(app);
            }
            if tiled {
                d.toggle_tiling();
            }
            for (win, r) in d.window_rects((w, h), k) {
                // Eight side by side on the smallest screen are narrow, and still usable.
                if !within(r) || r.w < 110 * k || r.h < 80 * k {
                    wrong.push(format!("{w}x{h} tiled={tiled} {:?} {r:?}", win.app));
                }
            }
        }
        let k = scale_for(w as u32, h as u32) as i32;
        let mut parts = vec![("dock", dock_rect(w, h, k))];
        parts.push(("control", control::panel_rect(w, k)));
        parts.extend((0..3).map(|i| ("icon", column_rect(i, k))));
        parts.extend((0..3).map(|i| ("notice", notification_rect(i, w, h, k))));
        for (name, r) in parts {
            if !within(r) {
                wrong.push(format!("{w}x{h} {name} {r:?}"));
            }
        }
        // The icons stand clear of the dock.
        let low = column_rect(2, k);
        if overlap(low, dock_rect(w, h, k)) {
            wrong.push(format!("{w}x{h} an icon under the dock"));
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_size_of_everything_can_be_chosen() {
    use zelqa_window::setting as s;
    let mut d = Desktop::new();
    d.set_viewport(1920, 1080);
    assert_eq!(d.k(), 1, "a 1080p monitor is one to one");
    assert!(d.set_app_setting(s::SCALE, 2));
    assert_eq!(d.k(), 2);
    assert!(d.set_app_setting(s::SCALE, 0));
    d.set_viewport(2880, 1864);
    assert_eq!(d.k(), 2);
    assert!(d.set_app_setting(s::SCALE, 1));
    assert_eq!(d.k(), 1);
    // Doubling is not taken where the desktop would not fit twice as large.
    d.set_viewport(1280, 800);
    assert!(d.set_app_setting(s::SCALE, 2));
    assert_eq!(d.k(), 1);
}

#[test]
fn the_keyboard_layout_is_kept_with_the_session_and_undone() {
    use zelqa_window::setting as s;
    let mut d = Desktop::new();
    assert_eq!(d.keyboard_layout(), 0);
    assert!(d.set_app_setting(s::LAYOUT, 4));
    assert_eq!(d.keyboard_layout(), 4);
    assert!(!d.set_app_setting(s::LAYOUT, 5));
    let restored = Desktop::restore_from_text(&d.to_session_text()).expect("session");
    assert_eq!(restored.keyboard_layout(), 4);
    assert!(d.undo());
    assert_eq!(d.keyboard_layout(), 0);
}

#[test]
fn what_the_desktop_cannot_see_in_a_hosted_editor_it_does_not_claim_to_have() {
    use crate::hosted::AppEvent;
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    // Something on the clipboard, copied from the terminal before the editor is opened.
    d.open_app(AppId::Terminal);
    for c in "ls æ".chars() {
        d.handle(if c == ' ' { Key::Space } else { Key::Char(c) });
    }
    assert!(d.copy_active_to_clipboard());
    d.host_app(AppId::Editor);
    d.open_app(AppId::Editor);
    let _ = d.app_events();
    // Nothing of it can be copied from here.
    assert!(!d.copy_active_to_clipboard());
    // A paste is typed into the app, with nothing held down.
    d.set_held_keys(false, true);
    assert!(d.paste_clipboard_selected());
    let typed: alloc::vec::Vec<Key> = d
        .app_events()
        .into_iter()
        .map(|e| match e {
            AppEvent::Key {
                app: AppId::Editor,
                key,
                shift: false,
                ctrl: false,
            } => key,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        typed,
        [Key::Char('l'), Key::Char('s'), Key::Space, Key::Char('æ')]
    );
    // A backup does not say it has notes it cannot read.
    assert!(d.create_backup());
    assert!(!d.backup_user_files().iter().any(|f| f.0 == "/notater.txt"));
    // Time travel shows no versions of its own: it sends the user to the app.
    d.toggle_timetravel();
    assert!(!d.timetravel_open);
    assert!(d.notifications.iter().any(|n| n.body.contains("Versjoner")));
    d.restore_note_revision();
    assert!(d.editor_text.is_empty());
    // A paste that is cut short is said to be, and a tab keeps the words apart.
    let _ = d.app_events();
    d.clipboard.copy(&"a\t".repeat(300));
    assert!(d.paste_clipboard_selected());
    let typed = d.app_events();
    assert_eq!(typed.len(), 512);
    assert!(matches!(
        typed[1],
        AppEvent::Key {
            key: Key::Space,
            ..
        }
    ));
    assert!(d.notifications.iter().any(|n| n.body.contains("512")));
}

#[test]
fn high_contrast_is_chosen_kept_and_told_to_the_apps() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Calculator);
    d.open_app(AppId::Calculator);
    d.app_events();
    let key = zelqa_window::setting::CONTRAST;
    let plain = d.appearance();
    assert!(d.set_app_setting(key, 1));
    assert_ne!(d.appearance().palette(), plain.palette());
    assert!(!d.set_app_setting(key, 1), "no change the second time");
    assert!(!d.set_app_setting(key, 7), "not a value of it");
    let told = d.app_events();
    assert!(
        told.iter()
            .any(|e| matches!(e, AppEvent::Size { contrast: true, .. })),
        "{told:?}"
    );
    let kept = d.kept_settings();
    assert!(kept.contains("kontrast=1\n"), "{kept}");
    let mut next = Desktop::new();
    next.take_kept_settings(&kept);
    assert_eq!(next.appearance(), d.appearance());
    assert!(d.set_app_setting(key, 0));
    assert_eq!(d.appearance(), plain);
}

#[test]
fn in_high_contrast_the_window_typed_in_has_a_signal_edge() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.open_app(AppId::Files);
    d.open_app(AppId::Editor);
    let rects = d.window_rects((1280, 800), 1);
    let (_, front) = rects[rects.len() - 1];
    for on in [1, 0] {
        d.set_app_setting(zelqa_window::setting::CONTRAST, on);
        let mut px = vec![0u32; 1280 * 800];
        d.render(&mut Canvas::new(&mut px, 1280, 800).unwrap());
        let signal = d.appearance().palette().signal;
        let signal = u32::from(signal.r) << 16 | u32::from(signal.g) << 8 | u32::from(signal.b);
        // Just left of the window, half way down.
        let at = (front.y + front.h / 2) * 1280 + front.x - 1;
        assert_eq!(px[at as usize] & 0x00ff_ffff == signal, on == 1, "{on}");
    }
}

#[test]
fn a_notice_is_heard_as_loud_as_chosen_and_kept_choices_are_not() {
    use zelqa_window::setting;
    let mut d = Desktop::new();
    d.notify("Hei", "på deg");
    assert_eq!(d.take_chime(false), Some((1, 64)));
    assert_eq!(d.take_chime(false), None);
    // Choosing how loud is heard at once, at that loudness.
    assert!(d.set_app_setting(setting::VOLUME, 90));
    assert_eq!(d.take_chime(false), Some((1, 90)));
    // Off is off.
    assert!(d.set_app_setting(setting::VOLUME, 0));
    d.notify("Hei", "igjen");
    assert_eq!(d.take_chime(false), None);
    assert!(!d.set_app_setting(setting::VOLUME, 101));
    for volume in [0, 1, 63, 64, 65, 100] {
        d.set_app_setting(setting::VOLUME, volume);
        let kept = d.kept_settings();
        let mut next = Desktop::new();
        next.take_kept_settings(&kept);
        assert_eq!(next.app_settings()[usize::from(setting::VOLUME)], volume);
    }
    let mut loud = Desktop::new();
    loud.take_kept_settings("volum=100\n");
    assert_eq!(loud.take_chime(false), None);
    assert_eq!(loud.app_settings()[usize::from(setting::VOLUME)], 100);
    // Whether there is a sound card is the machine's to say, not a choice.
    assert!(!loud.set_app_setting(setting::SOUND_CARD, 1));
    assert_eq!(loud.app_settings()[usize::from(setting::SOUND_CARD)], 0);
    loud.found_sound_card();
    assert_eq!(loud.app_settings()[usize::from(setting::SOUND_CARD)], 1);
}

#[test]
fn each_sound_can_be_turned_off_and_still_be_listened_to() {
    use zelqa_window::setting;
    let mut d = Desktop::new();
    assert_eq!(d.start_volume(), 64);
    assert!(d.set_app_setting(setting::START_SOUND, 0));
    assert_eq!(d.start_volume(), 0);
    assert!(d.set_app_setting(setting::NOTICE_SOUND, 0));
    d.notify("Hei", "på deg");
    assert_eq!(d.take_chime(false), None);
    d.set_app_setting(setting::PLAY, 0);
    assert_eq!(d.take_chime(false), Some((0, 64)));
    d.set_app_setting(setting::PLAY, 1);
    assert_eq!(d.take_chime(false), Some((1, 64)));
    d.set_app_setting(setting::PLAY, 2);
    assert_eq!(d.take_chime(false), None);
    // Silent is silent, also when asked for.
    d.set_app_setting(setting::VOLUME, 0);
    d.set_app_setting(setting::PLAY, 0);
    assert_eq!(d.take_chime(false), None);
}

#[test]
fn dragging_the_volume_is_heard_once_and_undo_leaves_it() {
    use zelqa_window::setting;
    let mut d = Desktop::new();
    // Dragged through many values with the button down: nothing until it is let go.
    for volume in [60, 50, 40, 30] {
        d.set_app_setting(setting::VOLUME, volume);
        assert_eq!(d.take_chime(true), None);
    }
    assert_eq!(d.take_chime(false), Some((1, 30)));
    assert_eq!(d.take_chime(false), None);
    // Undo takes back the switch that was turned, not the loudness chosen after it.
    assert!(d.set_app_setting(setting::START_SOUND, 0));
    assert!(d.set_app_setting(setting::VOLUME, 80));
    d.undo();
    let now = d.app_settings();
    assert_eq!(now[usize::from(setting::START_SOUND)], 1);
    assert_eq!(now[usize::from(setting::VOLUME)], 80);
    d.redo();
    let now = d.app_settings();
    assert_eq!(now[usize::from(setting::START_SOUND)], 0);
    assert_eq!(now[usize::from(setting::VOLUME)], 80);
}

#[test]
fn the_welcome_ends_when_its_window_goes_or_a_setting_is_searched_for() {
    use zelqa_window::setting;
    let now = |d: &Desktop| d.app_settings()[usize::from(setting::WELCOME)];
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Settings);
    let (x, y) = d.dock_button_center(AppId::Settings);
    let start = |d: &mut Desktop| {
        d.handle_pointer(x, y);
        d.set_app_setting(setting::WELCOME, 3);
        assert_eq!(now(d), 3);
    };
    start(&mut d);
    assert!(!d.set_app_setting(setting::WELCOME, 12));
    assert_eq!(now(&d), 3);
    // Not something for Undo.
    d.undo();
    assert_eq!(now(&d), 3);
    d.close_active();
    assert_eq!(now(&d), 0);
    start(&mut d);
    d.app_ended(AppId::Settings);
    assert_eq!(now(&d), 0);
    start(&mut d);
    d.toggle_search();
    for c in "bakgr".chars() {
        d.handle(Key::Char(c));
    }
    d.handle(Key::Enter);
    assert_eq!(now(&d), 0);
}

#[test]
fn what_an_app_says_it_shows_stands_in_the_report_while_it_is_open() {
    use crate::hosted::AppEvent;
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Settings);
    d.ask_description(AppId::Settings);
    assert!(d.app_events().is_empty(), "no window, nobody to ask");
    let (x, y) = d.dock_button_center(AppId::Settings);
    d.handle_pointer(x, y);
    d.app_events();
    d.ask_description(AppId::Settings);
    assert!(
        d.app_events()
            .contains(&AppEvent::Describe(AppId::Settings))
    );
    d.set_app_description(AppId::Settings, "bryter\tHøy kontrast\tav\nskrot\n".into());
    let report = d.a11y();
    let elements: std::vec::Vec<_> = report
        .iter()
        .filter(|l| l.starts_with("element "))
        .collect();
    assert_eq!(
        elements,
        ["element app=settings role=bryter name=\"Høy kontrast\" state=\"av\""]
    );
    d.app_ended(AppId::Settings);
    assert!(d.a11y().iter().all(|l| !l.starts_with("element ")));
}

/// As the display service does it when nothing has been chosen yet.
fn start(d: &mut Desktop, kept: Option<&str>) -> bool {
    let at_start = d.kept_settings();
    d.start_with(kept, &at_start)
}

#[test]
fn the_welcome_that_comes_by_itself_takes_its_window_with_it_when_it_is_over() {
    use zelqa_window::setting;
    let new = || {
        let mut d = Desktop::new();
        d.set_viewport(1280, 800);
        assert!(start(&mut d, None));
        d
    };
    let open = |d: &Desktop| {
        d.workspace()
            .windows
            .iter()
            .any(|w| w.app == AppId::Settings)
    };
    let waits = |d: &Desktop| d.kept_settings().contains("velkomst=venter\n");
    let mut d = new();
    assert!(open(&d) && waits(&d));
    assert_eq!(d.app_settings()[usize::from(setting::WELCOME)], 1);
    // It stands in the middle of the screen.
    let size = d.viewport();
    let r = d.window_rects(size, 1)[0].1;
    assert!(
        (r.x - (size.0 - r.x - r.w)).abs() <= 1,
        "not in the middle: {r:?}"
    );
    // A step further on it is not over, nor when it is minimized, and what is chosen
    // meanwhile is kept with the mark that it waits.
    d.set_app_setting(setting::WELCOME, 2);
    d.set_app_setting(setting::DARK, 0);
    d.toggle_minimize_active();
    assert!(waits(&d) && d.kept_settings().contains("mørk=0\n"));
    // A machine turned off now is welcomed again, with what was chosen.
    let mut again = Desktop::new();
    assert!(start(&mut again, Some(&d.kept_settings())));
    assert!(open(&again));
    assert_eq!(again.app_settings()[usize::from(setting::DARK)], 0);

    // Ferdig: the window goes, the screen is drawn again and the mark is gone.
    assert!(d.set_app_setting(setting::WELCOME, 0));
    assert!(!open(&d) && !waits(&d));
    let mut after = Desktop::new();
    assert!(!start(&mut after, Some(&d.kept_settings())));
    assert!(!open(&after));

    // Closed by its window, it is over too.
    let mut d = new();
    d.close_active();
    assert!(!waits(&d));
    // An app that stops by itself has not finished it.
    let mut d = new();
    d.app_ended(AppId::Settings);
    assert!(waits(&d));

    // Ended on another workspace, it goes from both.
    let mut d = new();
    d.new_workspace();
    d.open_app(AppId::Settings);
    d.set_app_setting(setting::WELCOME, 0);
    let windows: usize = d.workspaces.iter().map(|w| w.windows.len()).sum();
    assert_eq!(windows, 0);

    // Somebody who is already at work is left alone, and welcomed the next time.
    let mut d = Desktop::new();
    d.open_app(AppId::Terminal);
    assert!(!start(&mut d, None));
    assert!(!open(&d) && waits(&d));

    // A welcome that was asked for from Settings leaves the window where it is.
    let mut d = Desktop::new();
    d.open_app(AppId::Settings);
    d.set_app_setting(setting::WELCOME, 1);
    d.set_app_setting(setting::WELCOME, 0);
    assert!(open(&d));
}

#[test]
fn the_welcome_that_waits_is_not_lost_on_other_ways() {
    use zelqa_window::setting;
    let waits = |d: &Desktop| d.kept_settings().contains("velkomst=venter\n");
    let new = || {
        let mut d = Desktop::new();
        d.set_viewport(1280, 800);
        assert!(start(&mut d, None));
        d
    };
    // A saved session brought back.
    let mut d = new();
    d.save_session();
    assert!(d.restore_saved_session());
    assert!(waits(&d));
    assert_eq!(d.app_settings()[usize::from(setting::WELCOME)], 1);

    // Looking at how signing in will be, and closing that, is not the welcome, whether
    // by its button or by the window's.
    for by_window in [false, true] {
        let mut d = Desktop::new();
        d.open_app(AppId::Terminal);
        assert!(!start(&mut d, None));
        d.open_app(AppId::Settings);
        d.set_app_setting(setting::WELCOME, 11);
        assert_eq!(d.window_title(AppId::Settings), AppId::Settings.title());
        if by_window {
            d.close_active();
        } else {
            d.set_app_setting(setting::WELCOME, 0);
            assert!(
                d.workspace()
                    .windows
                    .iter()
                    .any(|w| w.app == AppId::Settings)
            );
        }
        assert!(waits(&d));
    }

    // With something of the desktop's own open, it waits.
    let mut d = Desktop::new();
    d.toggle_history();
    assert!(!start(&mut d, None));
    assert!(d.history_open && waits(&d));
    // A choice made before the disk was read stands, the other kept ones are taken,
    // and the welcome waits.
    let mut d = Desktop::new();
    let at_start = d.kept_settings();
    d.set_app_setting(setting::VOLUME, 33);
    let kept = "mørk=0\nbakgrunn=2\nvolum=80\ntastatur=1\nvelkomst=venter\n";
    assert!(!d.start_with(Some(kept), &at_start));
    let now = d.kept_settings();
    for line in ["mørk=0\n", "bakgrunn=2\n", "volum=33\n", "tastatur=1\n"] {
        assert!(now.contains(line), "{line:?} is not in {now:?}");
    }
    assert!(waits(&d));

    // A welcome that is asked for leaves the window, also while the first one waits.
    let mut d = Desktop::new();
    d.open_app(AppId::Terminal);
    assert!(!start(&mut d, None));
    d.open_app(AppId::Settings);
    d.set_app_setting(setting::WELCOME, 1);
    assert_eq!(d.window_title(AppId::Settings), AppId::Settings.title());
    d.set_app_setting(setting::WELCOME, 0);
    assert!(
        d.workspace()
            .windows
            .iter()
            .any(|w| w.app == AppId::Settings)
    );
    assert!(!waits(&d));

    // Side by side it takes its place among the others.
    let mut d = new();
    assert_eq!(d.window_title(AppId::Settings), "Velkommen");
    d.set_app_setting(setting::TILING, 1);
    d.open_app(AppId::Terminal);
    let size = d.viewport();
    let rects: Vec<_> = d.window_rects(size, 1).iter().map(|w| w.1).collect();
    assert_eq!(rects.len(), 2);
    assert!(
        rects[0].x + rects[0].w <= rects[1].x || rects[1].x + rects[1].w <= rects[0].x,
        "the welcome lies on the other window: {rects:?}"
    );
}

#[test]
fn a_restored_session_keeps_the_apps_in_their_own_processes() {
    let mut d = Desktop::new();
    for app in [AppId::Settings, AppId::Files, AppId::Images] {
        d.host_app(app);
    }
    d.found_sound_card();
    d.open_app(AppId::Files);
    d.save_session();
    d.close_active();
    assert!(d.restore_saved_session());
    for app in [AppId::Settings, AppId::Files, AppId::Images] {
        assert!(d.is_hosted(app), "{app:?} is no longer in its own process");
    }
    assert!(d.sound_card);
    assert!(d.workspace().windows.iter().any(|w| w.app == AppId::Files));
}

#[test]
fn a_user_is_made_from_what_is_said_and_only_the_password_unlocks() {
    use crate::account_answer as answer;
    use zelqa_window::field;
    let mut d = Desktop::new();
    assert!(!d.locked() && d.user_record().is_none());
    let type_in = |d: &mut Desktop, name: &str, password: &str| {
        d.said(field::NAME, name);
        d.said(field::PASSWORD, password);
    };
    // Without salt nothing is made; then a short password and no name are refused.
    type_in(&mut d, "Åse", "blåbær");
    assert_eq!(d.make_user(), answer::NO_ROOM);
    d.offer_salt([7; 16]);
    type_in(&mut d, "Åse", "abc");
    assert_eq!(d.make_user(), answer::TOO_SHORT);
    type_in(&mut d, "  ", "blåbær");
    assert_eq!(d.make_user(), answer::NAME);
    assert!(d.password_forgotten());
    type_in(&mut d, "Åse", "blåbær");
    assert_eq!(d.make_user(), answer::DONE);
    assert!(d.password_forgotten() && !d.locked());
    let record = d.user_record().unwrap();
    assert!(!record.contains("blåbær"));
    // A second user is not made over the first.
    d.offer_salt([8; 16]);
    type_in(&mut d, "Ola", "annet passord");
    assert_eq!(d.make_user(), answer::NO_ROOM);
    assert_eq!(d.user_name(), Some("Åse"));

    // After a restart the screen is locked until the right password.
    let mut again = Desktop::new();
    again.load_user(&record);
    assert!(again.locked());
    for (at, wrong) in ["blåbæ", "Blåbær", ""].into_iter().enumerate() {
        again.said(field::PASSWORD, wrong);
        again.set_uptime_seconds(at as u64);
        assert_eq!(again.log_in(), answer::WRONG);
        assert!(again.locked() && again.password_forgotten());
    }
    // Three wrong: a wait, in which even the right one is not looked at.
    again.said(field::PASSWORD, "blåbær");
    again.set_uptime_seconds(3);
    assert_eq!(again.log_in(), answer::WAIT);
    assert!(again.locked() && again.password_forgotten());
    again.said(field::PASSWORD, "blåbær");
    again.set_uptime_seconds(60);
    assert_eq!(again.log_in(), answer::DONE);
    assert!(!again.locked());

    // What is no record is no user, and locks nothing.
    let mut none = Desktop::new();
    none.load_user("tull");
    assert!(!none.locked() && none.user_record().is_none());
}

#[test]
fn the_settings_app_makes_the_user_and_hears_how_it_went() {
    use crate::account_answer as answer;
    use zelqa_window::{field, setting};
    let mut d = Desktop::new();
    let told = |d: &Desktop| {
        let now = d.app_settings();
        (
            now[usize::from(setting::ACCOUNT)],
            now[usize::from(setting::ACCOUNT_ANSWER)],
        )
    };
    assert_eq!(told(&d), (0, answer::NONE));
    d.offer_salt([1; 16]);
    d.said(field::NAME, "Ola");
    d.said(field::PASSWORD, "kort passord");
    d.set_app_setting(setting::key("lag konto").unwrap(), 1);
    assert_eq!(told(&d), (1, answer::DONE));
    // Only the settings app is heard.
    let mut other = Desktop::new();
    other.offer_salt([1; 16]);
    other.said(field::NAME, "Ola");
    other.said(field::PASSWORD, "kort passord");
    other.set_app_setting_from(AppId::Terminal, setting::MAKE_USER, 1);
    assert_eq!(told(&other), (0, answer::NONE));
}

/// A record of a user with the password "hemmelig".
fn user_record(name: &str) -> String {
    use zelqa_window::field;
    let mut made = Desktop::new();
    made.offer_salt([3; 16]);
    made.said(field::NAME, name);
    made.said(field::PASSWORD, "hemmelig");
    assert_eq!(made.make_user(), crate::account_answer::DONE);
    made.user_record().unwrap()
}

fn type_and_enter(d: &mut Desktop, text: &str) {
    for c in text.chars() {
        d.handle(Key::Char(c));
    }
    d.handle(Key::Enter);
}

#[test]
fn behind_the_sign_in_screen_nothing_is_reached() {
    use zelqa_window::setting;
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Editor);
    d.open_app(AppId::Editor);
    d.load_user(&user_record("Ola"));
    assert!(d.locked());
    d.app_events();
    let windows = d.workspace().windows.len();

    // No shortcut, click or choice gets past it, and nothing open is told or heard.
    for key in [Key::Find, Key::Escape, Key::Tab, Key::Char('q')] {
        d.handle(key);
    }
    for at in [
        d.dock_button_center(AppId::Terminal),
        d.control_button_center(),
        d.new_workspace_button_center(),
    ] {
        d.handle_pointer(at.0, at.1);
        d.app_release(at);
        d.move_over_apps(at.0, at.1);
        assert!(d.hover(at.0, at.1).is_none());
        assert!(!d.wheel(at.0, at.1, 1));
    }
    assert!(!d.set_app_setting(setting::DARK, 0));
    assert!(!d.set_app_setting(setting::WELCOME, 0));
    assert_eq!(d.app_settings()[usize::from(setting::DARK)], 1);
    assert!(d.locked() && !d.search_open && !d.control_open);
    assert_eq!(d.workspace().windows.len(), windows);
    assert_eq!(d.workspaces.len(), 1);
    assert!(d.app_events().is_empty(), "something reached an app");
    let told = d.a11y();
    assert_eq!(told.len(), 1);
    assert!(
        told[0].starts_with("sign-in name=\"Ola\" letters=1"),
        "{told:?}"
    );

    // Escape empties the field; a wrong password is said, and the next key unsays it.
    d.handle(Key::Escape);
    type_and_enter(&mut d, "feil");
    assert!(d.locked() && d.password_forgotten());
    assert!(d.a11y()[0].contains("word=\"Feil passord\""));
    d.handle(Key::Char('h'));
    assert!(d.a11y()[0].ends_with("letters=1 word=\"\""));
    d.handle(Key::Backspace);
    assert!(d.password_forgotten());
    // Enter on an empty field is no try.
    d.handle(Key::Enter);
    assert_eq!(d.account_answer(), crate::account_answer::NONE);

    // The arrow tries the password as Enter does; then everything is as it was.
    for c in "hemmelig".chars() {
        d.handle(Key::Char(c));
    }
    let arrow = d.sign_in_arrow_center();
    d.handle_pointer(arrow.0, arrow.1);
    assert!(!d.locked() && d.password_forgotten());
    assert_eq!(d.workspace().windows.len(), windows);
    assert_eq!(d.workspace().windows[0].app, AppId::Editor);
}

#[test]
fn the_sign_in_screen_can_be_looked_at_and_left() {
    use zelqa_window::setting;
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.open_app(AppId::Settings);
    for leave in [Key::Enter, Key::Escape] {
        assert!(d.set_app_setting(setting::WELCOME, 11));
        assert!(d.a11y()[0].contains("Slik ser innloggingen ut"));
        // Nothing is written in it, and it is not the welcome.
        d.handle(Key::Char('a'));
        assert_eq!(d.app_settings()[usize::from(setting::WELCOME)], 0);
        d.handle(leave);
        assert!(d.a11y().len() > 1);
    }
    d.set_app_setting(setting::WELCOME, 11);
    d.handle_pointer(5, 5);
    assert!(d.a11y().len() > 1);
}

#[test]
fn help_for_a_forgotten_password_comes_after_three_wrong_ones_and_unlocks_nothing() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.load_user(&user_record("Ola"));
    let link = d.sign_in_forgot_center();
    let forgot = |d: &Desktop| d.a11y()[0].starts_with("sign-in forgot: email=false");
    for _ in 0..2 {
        type_and_enter(&mut d, "feil");
    }
    d.handle_pointer(link.0, link.1);
    assert!(!forgot(&d), "offered before the third wrong one");
    type_and_enter(&mut d, "feil");
    d.handle_pointer(link.0, link.1);
    assert!(forgot(&d));
    // The page writes and sends nothing, and leaves the screen locked.
    for c in "hemmelig".chars() {
        d.handle(Key::Char(c));
    }
    assert!(d.password_forgotten() && d.locked());
    d.handle(Key::Escape);
    assert!(!forgot(&d) && d.locked());
    d.handle_pointer(link.0, link.1);
    let back = d.sign_in_back_center();
    d.handle_pointer(back.0, back.1);
    assert!(!forgot(&d) && d.locked());
    // The right one still lets in, when the wait is over.
    d.set_uptime_seconds(60);
    type_and_enter(&mut d, "hemmelig");
    assert!(!d.locked());
}

#[test]
fn what_was_kept_is_taken_behind_the_lock_too() {
    use zelqa_window::setting;
    let mut d = Desktop::new();
    d.load_user(&user_record("Ola"));
    let at_start = d.kept_settings();
    d.start_with(Some("bruker=1\nmørk=0\nvolum=80\n"), &at_start);
    let now = d.app_settings();
    assert_eq!(now[usize::from(setting::USER)], 1);
    assert_eq!(now[usize::from(setting::DARK)], 0);
    assert_eq!(now[usize::from(setting::VOLUME)], 80);
    assert!(d.locked());
}

#[test]
fn the_lock_drops_what_was_typed_before_it_and_says_what_went_wrong() {
    use crate::account_answer as answer;
    use zelqa_window::field;
    let mut d = Desktop::new();
    d.host_app(AppId::Editor);
    d.open_app(AppId::Editor);
    d.app_events();
    d.handle(Key::Char('x'));
    d.load_user(&user_record("Ola"));
    let events = d.app_events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, crate::hosted::AppEvent::Key { .. })),
        "{events:?}"
    );
    // Tab is the keyboard's way to the page about a forgotten password, when offered.
    d.handle(Key::Tab);
    assert!(d.a11y()[0].starts_with("sign-in name="));
    for _ in 0..3 {
        type_and_enter(&mut d, "feil");
    }
    assert!(
        d.a11y()[0].ends_with("forgot=offered (Tab)"),
        "{:?}",
        d.a11y()
    );
    d.handle(Key::Tab);
    assert!(d.a11y()[0].starts_with("sign-in forgot:"));

    let mut d = Desktop::new();
    d.offer_salt([5; 16]);
    d.said(field::NAME, &"æ".repeat(25));
    d.said(field::PASSWORD, "hemmelig");
    assert_eq!(d.make_user(), answer::NAME_LONG);
    assert!(d.password_forgotten() && d.user_record().is_none());
    d.said(field::NAME, "Ola");
    d.said(field::PASSWORD, "hemmelig");
    assert_eq!(d.make_user(), answer::DONE);
    d.user_not_kept();
    assert_eq!(d.account_answer(), answer::NOT_KEPT);
    assert!(d.user_record().is_none() && !d.locked());
}

/// The service's answer to a sign-in: the signature of the machine and the challenge in
/// the question, by `key`.
fn signed_answer(key: &ed25519_dalek::SigningKey, question: &str) -> String {
    use ed25519_dalek::Signer;
    let field = |name: &str| {
        let after = question.split_once(&format!("\"{name}\":\"")).unwrap().1;
        String::from(after.split_once('"').unwrap().0)
    };
    let message = format!(
        "zelqa-logginn-1\n{}\n{}\n",
        field("maskin"),
        field("utfordring")
    );
    let signature = key.sign(message.as_bytes()).to_bytes();
    let hex: String = signature.iter().map(|b| format!("{b:02x}")).collect();
    format!("{{\"ok\": true, \"signatur\": \"{hex}\"}}")
}

#[test]
fn a_code_from_the_users_address_lets_in_and_only_a_signed_one() {
    use crate::{account_answer as answer, mail_word as word};
    use zelqa_window::{field, setting};
    let key = ed25519_dalek::SigningKey::from_bytes(&[11; 32]);
    // Signed in, the address is registered: a code is asked for and handed back.
    let mut d = Desktop::new();
    d.offer_salt([6; 16]);
    d.said(field::NAME, "Ola");
    d.said(field::PASSWORD, "hemmelig");
    assert_eq!(d.make_user(), answer::DONE);
    let record = d.user_record().unwrap();
    let ask = |d: &mut Desktop, key: u8| {
        d.set_app_setting(key, 1);
        d.account_request()
    };
    d.said(field::EMAIL, "tull");
    assert_eq!(ask(&mut d, setting::SEND_CODE), None);
    assert_eq!(d.mail_word(), word::BAD_ADDRESS);
    // Not without the password, and nothing is sent.
    d.said(field::EMAIL, "tyv@x.no");
    for wrong in ["", "feil"] {
        d.said(field::OLD, wrong);
        assert_eq!(ask(&mut d, setting::SEND_CODE), None);
        assert_eq!(d.mail_word(), word::WRONG_PASSWORD);
    }
    d.said(field::OLD, "hemmelig");
    d.said(field::EMAIL, " Ola@X.no ");
    let (path, body) = ask(&mut d, setting::SEND_CODE).unwrap();
    assert_eq!(path, "https://konto.konfidensiell.no/v1/registrer");
    assert_eq!(body, "{\"epost\":\"ola@x.no\"}");
    d.account_reply(200, b"{\"ok\": true}");
    assert_eq!(d.mail_word(), word::SENT);
    d.offer_random([0x2a; 16]);
    d.said(field::CODE, "12345678");
    // Another address written since is not the one that is confirmed.
    d.said(field::EMAIL, "tyv@x.no");
    let (path, body) = ask(&mut d, setting::CONFIRM_MAIL).unwrap();
    assert!(body.contains("ola@x.no"), "{body}");
    assert!(path.ends_with("/v1/bekreft"), "{path}");
    assert!(body.contains(&"2a".repeat(16)), "{body}");
    assert!(!d.mail_confirmed());
    d.account_reply(403, b"{\"ok\": false}");
    assert_eq!(d.mail_word(), word::WRONG_CODE);
    d.said(field::CODE, "87654321");
    ask(&mut d, setting::CONFIRM_MAIL).unwrap();
    d.account_reply(200, b"{\"ok\": true}");
    assert!(d.mail_confirmed() && d.mail_word() == word::CONFIRMED);
    let mail = d.mail_record().unwrap();
    assert_eq!(
        mail,
        format!("maskin={}\nepost=ola@x.no\n", "2a".repeat(16))
    );

    // The next start: locked, three wrong ones, and the page.
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.trust_key(key.verifying_key().to_bytes());
    d.load_mail(&mail);
    d.load_user(&record);
    for _ in 0..3 {
        type_and_enter(&mut d, "feil");
    }
    d.handle(Key::Tab);
    assert!(d.a11y()[0].starts_with("sign-in forgot: email=true code-field=false"));
    d.handle(Key::Enter);
    let (path, _) = d.account_request().unwrap();
    assert!(path.ends_with("/v1/glemt"), "{path}");
    d.account_reply(200, b"{\"ok\": true}");
    assert!(d.a11y()[0].contains("code-field=true"));
    // Too old, and the page left and come back to: a new one can be sent for.
    d.handle(Key::Escape);
    d.handle(Key::Tab);
    assert!(d.a11y()[0].contains("code-field=true"));
    d.handle(Key::Tab);
    assert!(d.account_request().unwrap().0.ends_with("/v1/glemt"));
    d.account_reply(200, b"{\"ok\": true}");
    let new = d.sign_in_forgot_center();
    d.handle_pointer(new.0, new.1);
    assert!(d.account_request().unwrap().0.ends_with("/v1/glemt"));
    d.account_reply(200, b"{\"ok\": true}");
    let try_code = |d: &mut Desktop| {
        d.offer_random([7; 16]);
        type_and_enter(d, "11112222");
        d.account_request().unwrap()
    };
    // Enter once more while the answer is on its way says nothing of a wrong code.
    let (path, _) = try_code(&mut d);
    assert!(path.ends_with("/v1/logginn"), "{path}");
    d.handle(Key::Enter);
    assert_eq!(d.mail_word(), word::SENDING);
    d.account_reply(403, b"{\"ok\": false}");
    // Saying yes, a signature of another key, and no answer at all: still locked.
    let (path, question) = try_code(&mut d);
    assert!(path.ends_with("/v1/logginn"), "{path}");
    d.account_reply(200, b"{\"ok\": true}");
    assert!(d.locked());
    let other = ed25519_dalek::SigningKey::from_bytes(&[12; 32]);
    let (_, q) = try_code(&mut d);
    d.account_reply(200, signed_answer(&other, &q).as_bytes());
    assert!(d.locked());
    // An answer to an earlier question is not an answer to this one.
    let (_, q) = {
        d.offer_random([8; 16]);
        type_and_enter(&mut d, "11112222");
        d.account_request().unwrap()
    };
    d.account_reply(200, signed_answer(&key, &question).as_bytes());
    assert!(d.locked(), "an old answer was taken: {q}");
    let (_, q) = try_code(&mut d);
    d.account_reply(200, signed_answer(&key, &q).as_bytes());
    assert!(!d.locked());

    // In by a code, a new password is set without the old one, once.
    d.offer_salt([9; 16]);
    d.said(field::PASSWORD, "nytt passord");
    d.set_app_setting(setting::NEW_PASSWORD, 1);
    assert_eq!(d.account_answer(), answer::DONE);
    let changed = d.user_record().unwrap();
    assert_ne!(changed, record);
    d.offer_salt([10; 16]);
    d.said(field::OLD, "feil");
    d.said(field::PASSWORD, "enda et");
    d.set_app_setting(setting::NEW_PASSWORD, 1);
    assert_eq!(d.account_answer(), answer::WRONG);
    assert_eq!(d.mail_word(), word::NONE, "still says it was changed");
    assert_eq!(d.user_record().unwrap(), changed);
    d.said(field::OLD, "nytt passord");
    d.said(field::PASSWORD, "enda et");
    d.set_app_setting(setting::NEW_PASSWORD, 1);
    assert_eq!(d.account_answer(), answer::DONE);
    assert!(d.password_forgotten());
    // It could not be kept: the user is there still, with the password from before.
    d.user_not_kept();
    assert_eq!(d.account_answer(), answer::NOT_KEPT);
    assert_eq!(d.user_record().unwrap(), changed);
    assert_eq!(d.mail_word(), word::NONE);
    // Guessing the old one here is held back as on the lock screen.
    for _ in 0..3 {
        d.said(field::OLD, "gjett");
        d.set_app_setting(setting::NEW_PASSWORD, 1);
    }
    d.said(field::OLD, "nytt passord");
    d.said(field::PASSWORD, "enda et");
    d.set_app_setting(setting::NEW_PASSWORD, 1);
    assert_eq!(d.account_answer(), answer::WAIT);
    assert_eq!(d.user_record().unwrap(), changed);
}

#[test]
fn nothing_of_the_pointer_reaches_an_open_app_behind_the_lock() {
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Editor);
    d.open_app(AppId::Editor);
    d.set_app_size(AppId::Editor, 600, 400);
    let r = d.window_rects((1280, 800), 1)[0].1;
    let middle = (r.x + r.w / 2, r.y + r.h / 2);
    d.app_events();
    // Unlocked, both reach it.
    d.move_over_apps(middle.0, middle.1);
    d.wheel(middle.0, middle.1, 1);
    let events = d.app_events();
    for wanted in ["Pointer", "Wheel"] {
        assert!(
            events.iter().any(|e| format!("{e:?}").starts_with(wanted)),
            "no {wanted} in {events:?}"
        );
    }
    d.load_user(&user_record("Ola"));
    d.app_events();
    d.move_over_apps(middle.0, middle.1);
    d.wheel(middle.0, middle.1, 1);
    let events = d.app_events();
    assert!(events.is_empty(), "{events:?}");
}

#[test]
fn a_restored_session_keeps_the_user_and_the_address_and_no_welcome_opens_behind_the_lock() {
    let mail = format!("maskin={}\nepost=ola@x.no\n", "ab".repeat(16));
    let mut d = Desktop::new();
    d.save_session();
    d.offer_salt([2; 16]);
    d.said(zelqa_window::field::NAME, "Ola");
    d.said(zelqa_window::field::PASSWORD, "hemmelig");
    d.make_user();
    d.load_mail(&mail);
    d.set_storage(true);
    assert!(d.restore_saved_session());
    assert_eq!(d.user_name(), Some("Ola"));
    assert_eq!(d.mail_record().as_deref(), Some(mail.as_str()));
    assert!(d.storage);

    let mut d = Desktop::new();
    d.load_user(&user_record("Ola"));
    let at_start = d.kept_settings();
    assert!(!d.start_with(Some("velkomst=venter\n"), &at_start));
    type_and_enter(&mut d, "hemmelig");
    assert!(d.workspace().windows.is_empty());
    assert!(!d.kept_settings().contains("velkomst="));
}

#[test]
fn a_network_and_its_password_are_handed_on_once_and_not_kept() {
    use zelqa_window::{field, setting};
    let mut d = Desktop::new();
    d.said(field::NETWORK, "Blåbærstua");
    d.said(field::NETWORK_PASSWORD, "hemmelig1");
    // Only the settings app may ask.
    d.set_app_setting_from(AppId::Terminal, setting::JOIN, 1);
    assert_eq!(d.take_wifi_ask(), None);
    d.set_app_setting(setting::JOIN, 1);
    let both = crate::WifiAsk::Join("Blåbærstua\nhemmelig1".into());
    assert_eq!(d.take_wifi_ask(), Some(both));
    assert_eq!(d.take_wifi_ask(), None);
    // The password is gone once it is handed on.
    d.set_app_setting(setting::JOIN, 1);
    let empty = crate::WifiAsk::Join("Blåbærstua\n".into());
    assert_eq!(d.take_wifi_ask(), Some(empty));
    assert!(!format!("{:?}", d.wifi).contains("hemmelig"));
    d.said(field::NETWORK, "to\nlinjer");
    d.set_app_setting(setting::JOIN, 1);
    assert_eq!(d.take_wifi_ask(), None);
    d.set_app_setting(setting::LEAVE, 1);
    assert_eq!(d.take_wifi_ask(), Some(crate::WifiAsk::Leave));
}

#[test]
fn the_wifi_sign_shows_how_it_stands_and_opens_its_page() {
    use zelqa_window::setting;
    let mut d = Desktop::new();
    d.set_viewport(1280, 800);
    d.host_app(AppId::Settings);
    assert_eq!(d.wifi_button_center(), None);
    let picture = |d: &Desktop| {
        let mut px = vec![0u32; 1280 * 800];
        d.render(&mut zelqa_gfx::Canvas::new(&mut px, 1280, 800).unwrap());
        px
    };
    let without = picture(&d);
    assert!(d.set_wifi_sign(Some(crate::WifiSign::Alone)));
    assert!(!d.set_wifi_sign(Some(crate::WifiSign::Alone)));
    let (x, y) = d.wifi_button_center().unwrap();
    // The dot at its foot: grey on no network, blue on one.
    let dot = |px: &[u32]| {
        let at = (y as usize + 6) * 1280 + x as usize;
        let [_, r, _, b] = px[at].to_be_bytes();
        i32::from(b) - i32::from(r)
    };
    let alone = picture(&d);
    assert_ne!(alone, without);
    assert!(dot(&alone).abs() < 40, "{}", dot(&alone));
    d.set_wifi_sign(Some(crate::WifiSign::Joined));
    assert!(dot(&picture(&d)) > 100, "{}", dot(&picture(&d)));
    let said = |d: &Desktop, words: &str| d.a11y().iter().any(|l| l.contains(words));
    assert!(said(&d, "bar-button name=\"Wi-Fi\" state=\"tilkoblet\""));
    // From any page, a click opens the one about Wi-Fi.
    d.set_app_setting(setting::PAGE, 5);
    assert!(d.handle_pointer(x, y));
    assert_eq!(d.app_settings()[usize::from(setting::PAGE)], 0);
    assert!(d.workspace().active.is_some());
}

/// What the top bar shows is drawn again when it changes, though nothing else does.
#[test]
fn the_sign_for_the_wifi_is_drawn_again_from_what_is_kept() {
    use crate::control::WifiSign;
    let mut d = typing_desktop(AppId::Editor);
    let wall = look::wallpaper_pixels(d.wallpaper(), 1280, 800);
    let mut layers = layers::Layers::default();
    let mut px = wall.clone();
    for sign in [
        WifiSign::Alone,
        WifiSign::Joining,
        WifiSign::Joined,
        WifiSign::Alone,
    ] {
        assert!(d.set_wifi_sign(Some(sign)));
        let mut c = Canvas::new(&mut px, 1280, 800).unwrap();
        d.render_layers(&mut c, &wall, &mut layers, true);
        let mut full = wall.clone();
        let mut c = Canvas::new(&mut full, 1280, 800).unwrap();
        d.render_without_caret(&mut c);
        assert!(px == full, "{sign:?}");
    }
}
