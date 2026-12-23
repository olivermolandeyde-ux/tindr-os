// SPDX-License-Identifier: Apache-2.0
//! Host tests and decoder fuzzing for the experience models.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::backup::{BackupError, BackupManifest};
use crate::clipboard::{Clipboard, MAX_ENTRIES};
use crate::permissions::AccessReport;
use crate::session::{NoteRevision, Session, SessionError, SessionUi, WorkspaceState};
use crate::timetravel::Timeline;
use crate::undo::UndoStack;
use crate::{checksum, hex_decode, hex_encode};

#[test]
fn hex_roundtrip_and_rejects_bad_input() {
    assert_eq!(hex_encode(b"\x00\x7f\xff"), "007fff");
    assert_eq!(hex_decode("007FFF"), Some(vec![0x00, 0x7f, 0xff]));
    assert_eq!(hex_decode("0"), None);
    assert_eq!(hex_decode("zz"), None);
    assert_eq!(hex_decode("0g"), None);
}

#[test]
fn clipboard_history_orders_dedups_and_pins() {
    let mut clip = Clipboard::new();
    assert!(clip.is_empty());
    assert!(!clip.copy(""));
    assert!(!clip.copy(&"x".repeat(4097)));
    assert!(clip.copy("first"));
    assert!(clip.copy("second"));
    assert!(clip.copy("first"));
    assert_eq!(
        clip.entries()
            .iter()
            .map(|e| e.text.as_str())
            .collect::<Vec<_>>(),
        vec!["first", "second"]
    );
    assert_eq!(clip.current(), Some("first"));
    assert!(clip.toggle_pin(0));
    assert!(!clip.toggle_pin(9));
    assert_eq!(clip.select(1), Some(String::from("second")));
    assert_eq!(clip.current(), Some("second"));
    assert_eq!(clip.select(5), None);
    clip.clear_unpinned();
    assert_eq!(clip.len(), 1);
    assert_eq!(clip.current(), Some("first"));
    assert!(clip.remove(0).is_some());
    assert!(clip.is_empty());

    // Text keeps Norwegian letters and newlines.
    assert!(clip.copy("blåbærsyltetøy\næøå"));
    assert!(clip.copy("blåbærsyltetøy\næøå"));
    assert_eq!(clip.len(), 1);
    assert_eq!(clip.current(), Some("blåbærsyltetøy\næøå"));

    // Pinned entries survive trimming; unpinned entries drop from the back.
    let mut clip = Clipboard::new();
    for i in 0..MAX_ENTRIES {
        assert!(clip.copy(&format!("e{i}")));
    }
    assert!(clip.toggle_pin(MAX_ENTRIES - 1));
    assert!(clip.copy("overflow"));
    assert_eq!(clip.len(), MAX_ENTRIES);
    assert_eq!(clip.current(), Some("overflow"));
    assert!(clip.entries().iter().any(|e| e.pinned && e.text == "e0"));
    assert!(!clip.entries().iter().any(|e| e.text == "e1"));
}

#[test]
fn undo_stack_undoes_redoes_and_caps_history() {
    let mut stack = UndoStack::new(2);
    assert!(!stack.can_undo());
    assert_eq!(stack.undo("a"), None);
    assert_eq!(stack.redo("a"), None);
    stack.record("a");
    stack.record("b");
    stack.record("c");
    assert_eq!(stack.undo_depth(), 2);
    assert_eq!(stack.undo("d"), Some(String::from("c")));
    assert_eq!(stack.undo("c"), Some(String::from("b")));
    assert_eq!(stack.undo("b"), None);
    assert_eq!(stack.redo_depth(), 2);
    assert_eq!(stack.redo("b"), Some(String::from("c")));
    assert_eq!(stack.redo("c"), Some(String::from("d")));
    assert_eq!(stack.redo("d"), None);
    // A new edit discards the redo branch.
    assert_eq!(stack.undo("d"), Some(String::from("c")));
    assert!(stack.can_redo());
    stack.record("c");
    assert!(!stack.can_redo());
    stack.clear();
    assert!(!stack.can_undo());
}

#[test]
fn session_roundtrips_and_validates() {
    let mut session = Session::new();
    session.workspace_count = 3;
    session.current_workspace = 2;
    session.workspaces = vec![
        WorkspaceState {
            open_apps: vec![0],
            active_app: Some(0),
            tiling: true,
        },
        WorkspaceState::default(),
        WorkspaceState {
            open_apps: vec![1, 4, 7],
            active_app: Some(4),
            tiling: false,
        },
    ];
    session.open_apps = vec![1, 4, 7];
    session.active_app = Some(4);
    session.undo_entries = vec![String::from("snap-a"), String::from("snap-b")];
    session.undo_depth = 2;
    session.editor_text = String::from("Hei\nZelqa");
    session.ui = SessionUi {
        light_theme: true,
        animations: false,
        notifications: true,
        settings_index: 2,
        files_selected: 3,
        image_index: 1,
        calc_expr: String::from("12+30"),
        calc_shown: true,
        wallpaper: 3,
        prefs: 93,
    };
    session.notes = vec![
        NoteRevision {
            timestamp: 1000,
            label: String::from("første"),
            content: String::from("utkast\n"),
        },
        NoteRevision {
            timestamp: 2000,
            label: String::from("andre"),
            content: String::from("ferdig\nblåbær\n"),
        },
    ];
    assert!(session.clipboard.copy("blåbær"));
    assert!(session.clipboard.copy("rapport\nlinje 2"));
    assert!(session.clipboard.toggle_pin(1));
    let text = session.to_text();
    assert!(text.starts_with("ZELQA-SESSION 2\n"));
    let restored = Session::from_text(&text).expect("roundtrip");
    assert_eq!(restored, session);
    // A saved session keeps every workspace, the editor text, UI settings and
    // the note revisions, not only the current workspace.
    assert_eq!(restored.workspaces.len(), 3);
    assert_eq!(restored.workspaces[0].open_apps, vec![0]);
    assert_eq!(restored.editor_text, "Hei\nZelqa");
    assert_eq!(restored.notes.len(), 2);
    assert!(restored.ui.light_theme && !restored.ui.animations);

    // Unknown version, bad checksum, truncated body.
    let other_version = text.replace("ZELQA-SESSION 2", "ZELQA-SESSION 9");
    assert_eq!(
        Session::from_text(&other_version),
        Err(SessionError::Checksum)
    );
    let lines: Vec<&str> = other_version.lines().collect();
    let mut body = String::new();
    for line in &lines[..lines.len() - 1] {
        body.push_str(line);
        body.push('\n');
    }
    body.push_str(&crate::sum_line(&body));
    assert_eq!(Session::from_text(&body), Err(SessionError::Version));
    let mut corrupted = text.clone();
    corrupted.push('x');
    assert!(Session::from_text(&corrupted).is_err());
    assert!(Session::from_text(&text[..text.len() / 2]).is_err());
    assert_eq!(Session::from_text(""), Err(SessionError::Format));

    // Inconsistent active app and out-of-range values are rejected.
    let mut bad = Session::new();
    bad.active_app = Some(3);
    assert_eq!(bad.validate(), Err(SessionError::Range));
    let mut bad = Session::new();
    bad.current_workspace = 1;
    assert_eq!(bad.validate(), Err(SessionError::Range));
    let mut bad = Session::new();
    bad.workspace_count = 0;
    assert_eq!(bad.validate(), Err(SessionError::Range));
    let mut bad = Session::new();
    bad.workspaces[0].open_apps = vec![0; 65];
    bad.open_apps = vec![0; 65];
    assert_eq!(bad.validate(), Err(SessionError::Range));
    let mut bad = Session::new();
    bad.undo_depth = 1001;
    assert_eq!(bad.validate(), Err(SessionError::Range));
    let mut bad = Session::new();
    bad.workspace_count = 2;
    assert_eq!(bad.validate(), Err(SessionError::Range));
}

#[test]
fn session_decoder_rejects_bad_lines_without_panicking() {
    let mut session = Session::new();
    session.workspaces[0].open_apps = vec![2];
    session.workspaces[0].active_app = Some(2);
    session.open_apps = vec![2];
    session.active_app = Some(2);
    let valid = session.to_text();
    let body = &valid[..valid.rfind("\nsum ").unwrap() + 1];
    let cases = [
        "ZELQA-SESSION 2\nworkspaces 0 1\nwrong\n",
        "ZELQA-SESSION 2\nworkspaces 0 1\nws 1 999 999\nundo 0\nclip 0\n",
        "ZELQA-SESSION 2\nworkspaces 0 1\nws 0 none\nundo 0\nclip 1\nclip 0 5 6162\n",
        "ZELQA-SESSION 2\nworkspaces 0 1\nws 0 none\nundo 0\nclip 1\nclip 2 1 00\n",
    ];
    for case in cases {
        let mut text = String::from(case);
        text.push_str(&crate::sum_line(&text));
        assert!(Session::from_text(&text).is_err(), "accepted: {case}");
    }
    let mut valid_again = String::from(body);
    valid_again.push_str(&crate::sum_line(&valid_again));
    assert!(Session::from_text(&valid_again).is_ok());
}

#[test]
fn time_travel_picks_the_state_at_a_point_in_time() {
    let mut timeline = Timeline::new("/hjem/notat.txt");
    assert!(timeline.is_empty());
    assert!(timeline.record(10, "saved", b"one"));
    // Out-of-order timestamps are refused.
    assert!(!timeline.record(10, "saved", b"two"));
    assert!(timeline.record(30, "saved", b"two"));
    // Identical content at a later time is not duplicated.
    assert!(timeline.record(40, "saved", b"two"));
    assert_eq!(timeline.len(), 2);
    assert_eq!(timeline.newest().unwrap().label, "saved");
    assert_eq!(timeline.at(9), None);
    assert_eq!(timeline.at(10).unwrap().size, 3);
    assert_eq!(timeline.at(29).unwrap().size, 3);
    assert_eq!(timeline.at(30).unwrap().size, 3);
    assert_eq!(timeline.at(30).unwrap().checksum, checksum(b"two"));
    assert_eq!(timeline.rollback_target(30), None);
    assert_eq!(timeline.rollback_target(20).unwrap().timestamp, 10);
    assert_eq!(timeline.at(100).unwrap().timestamp, 30);

    // The revision list is capped at 64, oldest dropped.
    let mut long = Timeline::new("/a");
    for i in 0..70u64 {
        assert!(long.record(100 + i, "saved", format!("v{i}").as_bytes()));
    }
    assert_eq!(long.len(), 64);
    assert_eq!(long.revisions()[0].timestamp, 106);
}

#[test]
fn access_report_lists_declared_granted_denied_and_extra() {
    let mut report = AccessReport::new();
    assert!(!report.add("", &["files.read"], &[]));
    assert!(report.add(
        "Filbehandler",
        &["files.read", "files.write", "files.read"],
        &["files.read", "net.tcp"]
    ));
    assert!(report.add("Kalkulator", &[], &[]));
    assert_eq!(report.denied(0), vec![String::from("files.write")]);
    assert_eq!(report.extra(0), vec![String::from("net.tcp")]);
    assert_eq!(report.denied(5), Vec::<String>::new());
    assert_eq!(
        report.lines(),
        vec![
            String::from(
                "app Filbehandler: declared=files.read,files.write granted=files.read,net.tcp denied=files.write extra=net.tcp"
            ),
            String::from("app Kalkulator: declared=- granted=- denied=- extra=-"),
        ]
    );
}

#[test]
fn installed_packages_reports_the_denied_system_write() {
    assert!(!crate::permissions::policy_allows(
        "perm.file.write = /system/config"
    ));
    assert!(!crate::permissions::policy_allows(
        "perm.file.write = /system"
    ));
    assert!(crate::permissions::policy_allows(
        "perm.file.write = /notes/out.txt"
    ));
    assert!(crate::permissions::policy_allows("perm.net = tcp"));
    let report = crate::permissions::installed_packages();
    let apps = report.apps();
    assert_eq!(apps.len(), 3);
    assert_eq!(apps[0].app, "zelqa.limited");
    assert_eq!(apps[1].app, "zelqa.trusted");
    assert_eq!(apps[2].app, "zelqa.spinner");
    assert_eq!(
        report.denied(1),
        vec![String::from("perm.file.write = /system/config")]
    );
    assert!(report.denied(0).is_empty());
    assert!(report.denied(2).is_empty());
}

#[test]
fn backup_manifest_roundtrips_and_verifies_content() {
    let mut manifest = BackupManifest::new(1_700_000_000);
    assert!(!manifest.add("", b"x"));
    assert!(manifest.add("/hjem/notat.txt", "blåbær\n".as_bytes()));
    assert!(manifest.add("/hjem/bilde.bin", &[0u8, 1, 2, 255]));
    assert!(!manifest.add("/hjem/notat.txt", b"other"));
    let text = manifest.to_text();
    let parsed = BackupManifest::from_text(&text).expect("roundtrip");
    assert_eq!(parsed, manifest);
    assert_eq!(
        parsed.verify(&[
            ("/hjem/notat.txt", "blåbær\n".as_bytes()),
            ("/hjem/bilde.bin", &[0u8, 1, 2, 255]),
            ("/hjem/ekstra.txt", b"ignored"),
        ]),
        Ok(())
    );
    assert_eq!(
        parsed.verify(&[("/hjem/notat.txt", "blåbær\n".as_bytes())]),
        Err(BackupError::Missing)
    );
    assert_eq!(
        parsed.verify(&[
            ("/hjem/notat.txt", b"tampered\n"),
            ("/hjem/bilde.bin", &[0u8, 1, 2, 255]),
        ]),
        Err(BackupError::Mismatch)
    );
    // Version and checksum errors.
    let other_version = text.replace("ZELQA-BACKUP 1", "ZELQA-BACKUP 2");
    assert_eq!(
        BackupManifest::from_text(&other_version),
        Err(BackupError::Checksum)
    );
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    lines[0] = String::from("ZELQA-BACKUP 2");
    let mut body = String::new();
    for line in &lines[..lines.len() - 1] {
        body.push_str(line);
        body.push('\n');
    }
    let with_sum = format!("{body}{}", crate::sum_line(&body));
    assert_eq!(
        BackupManifest::from_text(&with_sum),
        Err(BackupError::Version)
    );
    assert_eq!(
        BackupManifest::from_text("ZELQA-BACKUP 1\n"),
        Err(BackupError::Format)
    );
    assert_eq!(BackupManifest::from_text(""), Err(BackupError::Format));
}

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state
}

#[test]
fn fuzz_session_and_backup_decoders() {
    let mut session = Session::new();
    session.workspace_count = 2;
    session.workspaces = vec![
        WorkspaceState {
            open_apps: vec![0, 3],
            active_app: Some(3),
            tiling: false,
        },
        WorkspaceState::default(),
    ];
    session.open_apps = vec![0, 3];
    session.active_app = Some(3);
    session.undo_entries = vec![String::from("snap")];
    session.undo_depth = 1;
    session.notes = vec![NoteRevision {
        timestamp: 1000,
        label: String::from("lagret"),
        content: String::from("blåbær\n"),
    }];
    assert!(session.clipboard.copy("blåbær"));
    let valid_session = session.to_text();
    let mut manifest = BackupManifest::new(42);
    assert!(manifest.add("/a/b.txt", b"hello"));
    assert!(manifest.add("/a/c.txt", b"world"));
    let valid_backup = manifest.to_text();

    let mut state = 0x51ed_270b_1234_5678u64;
    for round in 0..4000 {
        // Fully random text.
        let len = (lcg(&mut state) % 96) as usize;
        let mut random = String::new();
        for _ in 0..len {
            let pick = lcg(&mut state) % 40;
            let ch = match pick {
                0..=9 => char::from(b'0' + pick as u8),
                10..=19 => char::from(b'a' + (pick - 10) as u8),
                20..=25 => char::from(b'A' + (pick - 20) as u8),
                26 => '\n',
                27 => ' ',
                28 => 'æ',
                29 => 'ø',
                30 => 'å',
                _ => char::from(b'!' + pick as u8),
            };
            random.push(ch);
        }
        let _ = Session::from_text(&random);
        let _ = BackupManifest::from_text(&random);

        // Mutations of valid documents: byte flips, truncation and deletions.
        for valid in [&valid_session, &valid_backup] {
            let mut bytes = valid.as_bytes().to_vec();
            match round % 4 {
                0 => {
                    let pos = (lcg(&mut state) as usize) % bytes.len();
                    bytes[pos] ^= 1 << (lcg(&mut state) % 8);
                }
                1 => {
                    let cut = (lcg(&mut state) as usize) % bytes.len();
                    bytes.truncate(cut);
                }
                2 => {
                    let pos = (lcg(&mut state) as usize) % bytes.len();
                    bytes.remove(pos);
                }
                _ => {
                    let pos = (lcg(&mut state) as usize) % bytes.len();
                    bytes.insert(pos, b'x');
                }
            }
            let text = String::from_utf8_lossy(&bytes);
            if let Ok(session) = Session::from_text(&text) {
                assert!(session.validate().is_ok());
            }
            if let Ok(parsed) = BackupManifest::from_text(&text) {
                // A mutated manifest that still parses has a valid checksum.
                let encoded = parsed.to_text();
                assert_eq!(BackupManifest::from_text(&encoded), Ok(parsed));
            }
        }
    }
}

#[test]
fn a_session_saved_before_wallpapers_still_loads() {
    let text = Session::new().to_text();
    let mut body = String::new();
    let lines: Vec<&str> = text.lines().collect();
    for line in &lines[..lines.len() - 1] {
        let line = match line.strip_prefix("ui ") {
            // Without the last two: the wallpaper and what came after it.
            Some(_) => line.rsplit_once(' ').expect("fields").0,
            None => line,
        };
        let line = match line.strip_prefix("ui ") {
            Some(_) => line.rsplit_once(' ').expect("fields").0,
            None => line,
        };
        body.push_str(line);
        body.push('\n');
    }
    body.push_str(&crate::sum_line(&body));
    let old = Session::from_text(&body).expect("eight ui fields");
    assert_eq!((old.ui.wallpaper, old.ui.prefs), (0, 0));
}
