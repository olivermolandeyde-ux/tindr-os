// SPDX-License-Identifier: Apache-2.0
//! `test=kernel-boot`: proves the hand-off from zelqa-boot is complete and correct.

use crate::kprintln;
use crate::phys::Identity;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use zelqa_acpi::{Acpi, PhysMem};
use zelqa_bootinfo::{BootInfo, PixelFormat, Range};
use zelqa_desktop::{AppId, Desktop, Key};
use zelqa_efi::memmap::{MemoryMap, kind};

pub fn kernel_boot(
    bi: &BootInfo,
    map: &MemoryMap<'_>,
    mem: &Identity<'_>,
    acpi: Option<&Acpi<'_, Identity<'_>>>,
    entered: u64,
) -> Result<(), &'static str> {
    // Memory map: present, sane, and it accounts for the kernel and the BootInfo itself.
    if map.is_empty() || !map.is_non_overlapping() {
        return Err("memory map is empty or overlapping");
    }
    let usable = map.usable_bytes();
    kprintln!(
        "memory: {} descriptors, {} MiB usable",
        map.len(),
        usable >> 20
    );
    if usable < 64 << 20 {
        return Err("less than 64 MiB usable memory");
    }
    let inside = |r: Range, k: u32| {
        map.iter().any(|d| {
            d.kind == k
                && r.base >= d.phys_start
                && r.end().zip(d.phys_end()).is_some_and(|(e, de)| e <= de)
        })
    };
    if !inside(bi.kernel_image, kind::LOADER_CODE) {
        return Err("kernel image is not inside loader-code memory");
    }
    let me = Range {
        base: core::ptr::from_ref(bi) as u64,
        size: size_of::<BootInfo>() as u64,
    };
    if !inside(me, kind::LOADER_DATA) {
        return Err("BootInfo is not inside loader-data memory");
    }
    let here_va = kernel_boot as *const () as u64;
    let here_pa = zelqa_paging::phys_from_virt(here_va).unwrap_or(here_va);
    let here = Range {
        base: here_pa,
        size: 1,
    };
    if !bi.kernel_image.contains(&here) {
        return Err("running code is outside the reported kernel image");
    }
    kprintln!(
        "kernel image: {:#x}..{:#x} ({} KiB)",
        bi.kernel_image.base,
        bi.kernel_image.base + bi.kernel_image.size,
        bi.kernel_image.size >> 10
    );

    // Framebuffer: valid geometry and really writable.
    let fb = &bi.framebuffer;
    fb.validate()?;
    if fb.format == PixelFormat::None {
        return Err("no framebuffer in BootInfo");
    }
    kprintln!(
        "framebuffer: {}x{} stride {} {:?} at {:#x}",
        fb.width,
        fb.height,
        fb.stride,
        fb.format,
        fb.memory.base
    );
    let last = fb.memory.base
        + (u64::from(fb.stride) * u64::from(fb.height - 1) + u64::from(fb.width - 1)) * 4;
    let px = last as *mut u32;
    // SAFETY: `validate` proved the last pixel lies inside the framebuffer range GOP reported;
    // it is identity mapped and owned by the kernel after ExitBootServices.
    let ok = unsafe {
        let old = px.read_volatile();
        px.write_volatile(0x00C0_FFEE);
        let seen = px.read_volatile();
        px.write_volatile(old);
        seen == 0x00C0_FFEE
    };
    if !ok {
        return Err("framebuffer write did not read back");
    }

    // ACPI: the RSDP the loader found leads to a valid XSDT with tables.
    let acpi = acpi.ok_or("no valid ACPI tables from the RSDP")?;
    let mut sigs = [[0u8; 4]; 24];
    let mut n = 0;
    for t in acpi.tables().take(sigs.len()) {
        sigs[n] = t.signature();
        n += 1;
    }
    if n == 0 {
        return Err("XSDT lists no valid tables");
    }
    let mut line = [0u8; 24 * 5];
    let mut len = 0;
    for s in &sigs[..n] {
        line[len..len + 4].copy_from_slice(s);
        line[len + 4] = b' ';
        len += 5;
    }
    kprintln!(
        "acpi: {} tables: {}",
        n,
        core::str::from_utf8(&line[..len]).unwrap_or("?").trim_end()
    );
    if !crate::log::has_serial() {
        return Err("no console UART found");
    }

    // The command line came through intact, and the loader's timestamps are ordered.
    if bi.cmdline.is_empty()
        || mem
            .read(bi.cmdline.base, bi.cmdline.size as usize)
            .is_none()
    {
        return Err("command line missing or unreadable");
    }
    if !(bi.loader_start_ticks <= bi.loader_end_ticks && bi.loader_end_ticks <= entered) {
        return Err("loader timestamps are out of order");
    }
    if bi.ticks_per_second != crate::arch::ticks_per_second() {
        return Err("loader and kernel disagree on the counter frequency");
    }
    if bi.ticks_per_second != 0 {
        let ms = |t: u64| t * 1000 / bi.ticks_per_second;
        kprintln!(
            "loader: {} ms in zelqa-boot, counter at kernel entry {} ms",
            ms(bi.loader_end_ticks - bi.loader_start_ticks),
            ms(entered)
        );
    }
    let probe = "Blåbærsyltetøy æøå ÆØÅ";
    kprintln!("utf-8: {probe}");
    if !crate::memory::is_online() {
        return Err("kernel heap is not online");
    }
    if let Some((total, free)) =
        crate::memory::with_heap(|h| (h.frames().total_frames(), h.frames().free_frames()))
    {
        kprintln!(
            "memory: {} MiB managed, {} MiB free",
            (total * zelqa_frames::FRAME_SIZE) >> 20,
            (free * zelqa_frames::FRAME_SIZE) >> 20
        );
    }
    if let Some(st) = crate::memory::stats() {
        kprintln!(
            "heap: {} objects, {} bytes in use, {} frames held",
            st.user_objects,
            st.user_bytes,
            st.held_frames()
        );
        if st.user_objects != 0 {
            return Err("kernel heap is not empty at end of kernel-boot");
        }
    }
    Ok(())
}

/// M16 T7: builds the search index over 100 000 files and measures the worst
/// query. Reports `ZELQA-METRIC search_query_us <worst>` and a separate index
/// build time in the log. The answer sets are checked, so a fast wrong search
/// cannot pass.
/// M16 T8: the filesystem recovers from 50 simulated power cuts in a row.
pub fn fs_crash() -> Result<(), &'static str> {
    zelqa_fs::selftest_quick().map_err(|_| "zelqa-fs quick selftest failed")
}

/// M20 T3: real VFS time travel. Two versions of a user file are written,
/// the revision list is checked, the file is rolled back to the first version
/// and the old bytes must be back on disk. A rollback to the newest revision
/// is refused.
pub fn experience_timetravel() -> Result<(), &'static str> {
    crate::unix::reset().map_err(|_| "unix reset failed")?;
    let path = "/home/notat.txt";
    let first = "første versjon\n".as_bytes();
    let second = "andre versjon\n".as_bytes();
    crate::unix::write_file_path(path, first).map_err(|_| "write of version one failed")?;
    crate::unix::write_file_path(path, second).map_err(|_| "write of version two failed")?;
    let revisions = crate::unix::revisions(path);
    if revisions.len() != 2 {
        return Err("expected two recorded revisions");
    }
    if revisions[0].checksum != zelqa_experience::checksum(first)
        || revisions[1].checksum != zelqa_experience::checksum(second)
        || revisions[0].size != first.len() as u64
        || revisions[1].size != second.len() as u64
    {
        return Err("revision metadata does not match the written content");
    }
    if revisions[0].timestamp >= revisions[1].timestamp {
        return Err("revision timestamps are not increasing");
    }
    let first_at = revisions[0].timestamp;
    let restored =
        crate::unix::rollback_file(path, first_at).map_err(|_| "rollback to version one failed")?;
    if restored.timestamp != first_at || restored.checksum != zelqa_experience::checksum(first) {
        return Err("rollback returned the wrong target revision");
    }
    let content = crate::unix::read_file_path(path).map_err(|_| "read after rollback failed")?;
    if content != first {
        return Err("the file does not have the old content after rollback");
    }
    let after = crate::unix::revisions(path);
    if after.len() != 3 || after[2].label != "rollback" {
        return Err("the rollback was not recorded as a new revision");
    }
    if crate::unix::rollback_file(path, u64::MAX).is_ok() {
        return Err("a rollback to the newest revision must be refused");
    }
    if crate::unix::rollback_file(path, 0).is_ok() {
        return Err("a rollback before the first revision must be refused");
    }
    // Rolling back to content that is already current is idempotent and does
    // not add a duplicate revision.
    if crate::unix::rollback_file(path, first_at).is_err()
        || crate::unix::revisions(path).len() != 3
        || crate::unix::read_file_path(path).map_err(|_| "read after repeat failed")? != first
    {
        return Err("a repeated rollback must keep the old content and revision count");
    }
    // M20 T3: feed the real VFS revisions into the desktop time-travel view and
    // roll the note back through its UI to the selected stored revision.
    let mut loaded: Vec<(u64, String, String)> = Vec::new();
    for revision in crate::unix::revisions(path) {
        let bytes = crate::unix::revision_content(path, revision.timestamp)
            .map_err(|_| "revision content missing")?;
        let text = String::from_utf8(bytes).map_err(|_| "revision is not UTF-8")?;
        loaded.push((revision.timestamp, revision.label, text));
    }
    let mut d = Desktop::new();
    if !d.load_note_revisions(&loaded) {
        return Err("the desktop refused the VFS revisions");
    }
    d.toggle_timetravel();
    let _ = d.handle(Key::Up);
    let target = d
        .selected_revision_timestamp()
        .ok_or("desktop time travel has no selected revision")?;
    let _ = d.handle(Key::Enter);
    if d.note_content() != "andre versjon\n" {
        return Err("desktop time travel did not restore the selected VFS content");
    }
    if d.note_revisions().len() != 4 {
        return Err("desktop time travel did not record the rollback");
    }
    // The revision chosen in the desktop drives the real VFS rollback.
    crate::unix::rollback_file(path, target)
        .map_err(|_| "VFS rollback of desktop target failed")?;
    let rolled =
        crate::unix::read_file_path(path).map_err(|_| "read after desktop rollback failed")?;
    if rolled != "andre versjon\n".as_bytes() || d.note_content() != "andre versjon\n" {
        return Err("the VFS file and the desktop disagree after the desktop rollback");
    }
    kprintln!(
        "experience-timetravel: file {} revisions {} -> {} restored {} bytes desktop=ok",
        path,
        revisions.len(),
        after.len(),
        content.len()
    );
    Ok(())
}

/// M20 T6: saves a desktop session to the real user filesystem, reads it
/// back from disk as after a restart and proves the rebuilt desktop matches.
pub fn experience_session() -> Result<(), &'static str> {
    crate::unix::reset().map_err(|_| "unix reset failed")?;
    let mut d = Desktop::new();
    d.new_workspace();
    let _ = d.switch_workspace(0);
    d.open_app(AppId::Editor);
    for ch in "økt".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    d.open_app(AppId::Terminal);
    for ch in "ls".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    d.toggle_clipboard();
    if !d.copy_active_to_clipboard() {
        return Err("clipboard copy from the terminal failed");
    }
    let _ = d.handle(Key::Escape);
    let text = d.to_session_text();
    let path = "/home/session.zelqa";
    crate::unix::write_file_path(path, text.as_bytes())
        .map_err(|_| "session write to the user filesystem failed")?;
    let stored = crate::unix::read_file_path(path)
        .map_err(|_| "session read from the user filesystem failed")?;
    let stored_text = String::from_utf8(stored).map_err(|_| "stored session is not UTF-8")?;
    if stored_text != text {
        return Err("session file on disk differs from the saved text");
    }
    drop(d);
    let restored =
        Desktop::restore_from_text(&stored_text).map_err(|_| "saved session does not restore")?;
    if restored.to_session_text() != text {
        return Err("restored desktop session differs from the saved one");
    }
    let session = restored.to_session();
    if session.workspace_count != 2
        || session.current_workspace != 0
        || session.open_apps.len() != 2
        || session.active_app != Some(1)
        || session.clipboard.len() != 1
        || session.clipboard.current() != Some("ls")
    {
        return Err("restored session fields do not match the saved desktop");
    }
    kprintln!(
        "experience-session: file {} {} bytes, workspaces {} apps {} active {:?} clipboard {}",
        path,
        stored_text.len(),
        session.workspace_count,
        session.open_apps.len(),
        session.active_app,
        session.clipboard.len()
    );
    Ok(())
}

fn permission_strings(pkg: &zelqa_package::Package<'_>) -> Vec<String> {
    let perms = &pkg.manifest.permissions;
    let mut out = Vec::new();
    for path in &perms.file_read {
        out.push(format!("perm.file.read = {path}"));
    }
    for path in &perms.file_write {
        out.push(format!("perm.file.write = {path}"));
    }
    if perms.udp {
        out.push(String::from("perm.net = udp"));
    }
    if perms.tcp {
        out.push(String::from("perm.net = tcp"));
    }
    for (vendor, device) in &perms.devices {
        out.push(format!("perm.device = {vendor:04x}:{device:04x}"));
    }
    for name in &perms.registry {
        out.push(format!("perm.registry = {name}"));
    }
    for name in &perms.gates {
        out.push(format!("perm.gate = {name}"));
    }
    out
}

/// M20 T7: builds the access report from the real signed app packages in the
/// initrd and checks that the limited app's sandbox denies undeclared paths.
pub fn experience_permissions() -> Result<(), &'static str> {
    const INITRD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/initrd.img"));
    let archive = zelqa_initrd::Archive::parse(INITRD).map_err(|_| "initrd parse failed")?;
    let names = crate::apps::app_names(&archive);
    let expected = ["zelqa.limited", "zelqa.trusted", "zelqa.spinner"];
    if names.as_slice() != expected {
        return Err("the signed app list differs from the expected packages");
    }
    let mut report = zelqa_experience::permissions::AccessReport::new();
    for name in &names {
        let (_, pkg) = crate::apps::find_app(&archive, name).map_err(|_| "app lookup failed")?;
        let rights = permission_strings(&pkg);
        let declared: Vec<&str> = rights.iter().map(String::as_str).collect();
        let granted: Vec<&str> = declared
            .iter()
            .copied()
            .filter(|right| zelqa_experience::permissions::policy_allows(right))
            .collect();
        if !report.add(name, &declared, &granted) {
            return Err("empty app name in the access report");
        }
    }
    let lines = report.lines();
    let expected_lines = zelqa_experience::permissions::installed_packages().lines();
    if lines != expected_lines {
        return Err("the access report differs from the shared installed-package rights");
    }
    if lines.len() != 3
        || zelqa_experience::permissions::installed_packages()
            .apps()
            .len()
            != 3
    {
        return Err("the access report does not list the three installed packages");
    }
    let (_, limited) = crate::apps::find_app(&archive, "zelqa.limited")
        .map_err(|_| "limited package lookup failed")?;
    let sandbox = crate::apps::AppSandbox::from_package(&limited);
    if !sandbox.allows_path("/notes/public.txt", false)
        || !sandbox.allows_path("/notes/out.txt", true)
        || sandbox.allows_path("/notes/secret.txt", false)
        || sandbox.allows_path("/notes/public.txt", true)
    {
        return Err("the limited sandbox does not allow exactly its declared paths");
    }
    kprintln!(
        "experience-permissions: packages 3 lines 3 denied-probe=files.read:/notes/secret.txt"
    );
    Ok(())
}

fn backup_refs(files: &[(String, Vec<u8>)]) -> Vec<(&str, &[u8])> {
    files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_slice()))
        .collect()
}

/// M20 T8: built-in backup against the real user filesystem. Two user files
/// are written, a manifest is created and verified, a tampered file is
/// detected as a mismatch, the backup bytes are restored and verify again,
/// and a corrupted manifest is rejected.
pub fn experience_backup() -> Result<(), &'static str> {
    use zelqa_experience::backup::{BackupError, BackupManifest};
    crate::unix::reset().map_err(|_| "unix reset failed")?;
    let note_path = "/home/notat.txt";
    let csv_path = "/home/budsjett.csv";
    let note = "backup av notater\n".as_bytes();
    let csv = "kategori,belop\nmat,420\n".as_bytes();
    crate::unix::write_file_path(note_path, note).map_err(|_| "note write failed")?;
    crate::unix::write_file_path(csv_path, csv).map_err(|_| "csv write failed")?;
    let mut manifest = BackupManifest::new(1_700_000_000);
    let mut backed: Vec<(String, Vec<u8>)> = Vec::new();
    for path in [note_path, csv_path] {
        let content = crate::unix::read_file_path(path).map_err(|_| "backup read failed")?;
        if !manifest.add(path, &content) {
            return Err("manifest rejected a backed-up file");
        }
        backed.push((String::from(path), content));
    }
    let text = manifest.to_text();
    let manifest_len = text.len();
    let parsed = BackupManifest::from_text(&text).map_err(|_| "manifest did not parse")?;
    let live = backup_refs(&backed);
    parsed
        .verify(&live)
        .map_err(|_| "fresh backup did not verify")?;
    // T8: persist the manifest and backup copies in the user filesystem so a
    // restart can restore from the stored backup instead of test memory.
    crate::unix::mkdir_path("/home/backup").map_err(|_| "backup dir failed")?;
    let stored_manifest = "/home/backup/manifest.zelqa";
    crate::unix::write_file_path(stored_manifest, text.as_bytes())
        .map_err(|_| "manifest write failed")?;
    let stored_note = "/home/backup/notat.txt";
    let stored_csv = "/home/backup/budsjett.csv";
    crate::unix::write_file_path(stored_note, note).map_err(|_| "backup copy write failed")?;
    crate::unix::write_file_path(stored_csv, csv).map_err(|_| "backup copy write failed")?;
    drop(manifest);
    drop(backed);
    // Tamper with the note on disk and prove the mismatch is detected.
    let tampered = "endret etter backup\n".as_bytes();
    crate::unix::write_file_path(note_path, tampered).map_err(|_| "tamper write failed")?;
    let stored_text =
        crate::unix::read_file_path(stored_manifest).map_err(|_| "stored manifest read failed")?;
    let stored_parsed = BackupManifest::from_text(
        core::str::from_utf8(&stored_text).map_err(|_| "stored manifest is not UTF-8")?,
    )
    .map_err(|_| "stored manifest did not parse")?;
    let mut changed: Vec<(String, Vec<u8>)> = Vec::new();
    for path in [note_path, csv_path] {
        let content = crate::unix::read_file_path(path).map_err(|_| "verify read failed")?;
        changed.push((String::from(path), content));
    }
    let changed_refs = backup_refs(&changed);
    if stored_parsed.verify(&changed_refs) != Err(BackupError::Mismatch) {
        return Err("a changed user file was not detected as a mismatch");
    }
    // Restore from the stored backup copies in the VFS and verify again.
    let saved_note =
        crate::unix::read_file_path(stored_note).map_err(|_| "stored backup note read failed")?;
    crate::unix::write_file_path(note_path, &saved_note).map_err(|_| "restore write failed")?;
    let restored = crate::unix::read_file_path(note_path).map_err(|_| "restore read failed")?;
    if restored != note {
        return Err("restored note differs from the backup bytes");
    }
    let mut after: Vec<(String, Vec<u8>)> = Vec::new();
    for path in [note_path, csv_path] {
        let content = crate::unix::read_file_path(path).map_err(|_| "post-restore read failed")?;
        after.push((String::from(path), content));
    }
    let after_refs = backup_refs(&after);
    stored_parsed
        .verify(&after_refs)
        .map_err(|_| "restored files did not verify")?;
    // A corrupted manifest checksum is rejected.
    let mut broken = stored_text;
    if broken.len() >= 2 {
        let pos = broken.len() - 2;
        let digit = &mut broken[pos];
        *digit = if *digit == b'0' { b'1' } else { b'0' };
    }
    let broken_text = String::from_utf8(broken).map_err(|_| "broken manifest is not UTF-8")?;
    if BackupManifest::from_text(&broken_text) != Err(BackupError::Checksum) {
        return Err("a corrupted manifest checksum was accepted");
    }
    kprintln!(
        "experience-backup: files {} manifest {} bytes stored=ok verify=ok mismatch=detected restore=ok",
        parsed.files.len(),
        manifest_len
    );
    Ok(())
}

/// M20 experience checks that run inside the kernel before the UI scripts.
pub fn experience() -> Result<(), &'static str> {
    experience_timetravel()?;
    experience_session()?;
    experience_permissions()?;
    experience_backup()
}

pub fn search_bench() -> Result<(), &'static str> {
    let mut index = zelqa_search::Index::new();
    let build_start = crate::time::now();
    for i in 0..100_000u32 {
        index.insert(&format!("/var/lib/dir{}/fil-{:06}.txt", i % 100, i));
    }
    index.insert("/docs/rapport-aarsregnskap-2026.txt");
    index.build();
    let build_us = crate::time::now().saturating_sub(build_start) / 1000;
    if index.len() != 100_001 {
        return Err("the search index does not hold 100 001 files");
    }
    let queries = [
        ("FIL-050000", 1usize, 1usize),
        ("fil-05", 10_000, 25),
        ("RAPPORT", 1, 10),
        ("fil-", 100_000, 100),
        ("finnes-ikke", 0, 10),
    ];
    let mut out = Vec::new();
    let mut worst_us = 0u64;
    for (query, expect_total, cap) in queries {
        let start = crate::time::now();
        let total = index.search(query, cap, &mut out);
        let us = crate::time::now().saturating_sub(start) / 1000;
        worst_us = worst_us.max(us);
        if total != expect_total {
            return Err("the search returned the wrong number of matches");
        }
        match query {
            "FIL-050000" => {
                if out.len() != 1 || out[0] != "/var/lib/dir0/fil-050000.txt" {
                    return Err("the search missed fil-050000.txt");
                }
            }
            "RAPPORT" => {
                if out.len() != 1 || out[0] != "/docs/rapport-aarsregnskap-2026.txt" {
                    return Err("the search missed the hand-inserted report");
                }
            }
            "fil-05" | "fil-" => {
                if out.len() != cap
                    || !out.iter().all(|p| {
                        zelqa_search::file_name(p)
                            .to_ascii_lowercase()
                            .starts_with(query.to_ascii_lowercase().as_str())
                    })
                {
                    return Err("the search returned a wrong prefix hit");
                }
            }
            _ => {
                if !out.is_empty() {
                    return Err("the search invented a match");
                }
            }
        }
    }
    kprintln!(
        "search-bench: {} files, index built in {} us, worst query {} us",
        index.len(),
        build_us,
        worst_us
    );
    crate::kprintln!("ZELQA-METRIC search_query_us {worst_us}");
    if worst_us == 0 {
        return Err("the search clock did not advance");
    }
    Ok(())
}
