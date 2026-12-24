// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use super::*;

#[derive(Default)]
struct Disk {
    files: BTreeMap<String, Vec<u8>>,
    folders: BTreeSet<String>,
}

impl Disk {
    fn parent(&self, path: &str) -> bool {
        let at = path.rfind('/').unwrap_or(0);
        self.folders.contains(&path[..at])
    }
}

impl Files for Disk {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        self.files.get(path).cloned().ok_or(())
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), ()> {
        if !self.parent(path) || self.folders.contains(path) {
            return Err(());
        }
        self.files.insert(path.into(), data.into());
        Ok(())
    }
    fn touch(&mut self, path: &str) -> Result<(), ()> {
        if self.files.contains_key(path) {
            return Ok(());
        }
        self.write(path, b"")
    }
    fn list(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        if !self.folders.contains(path) {
            return Err(());
        }
        let under = format!("{path}/");
        let mut out = Vec::new();
        let folders = self.folders.iter().map(|f| (f, "/"));
        for (name, end) in folders.chain(self.files.keys().map(|f| (f, ""))) {
            if let Some(rest) = name.strip_prefix(&under)
                && !rest.contains('/')
            {
                out.extend_from_slice(format!("{rest}{end}\n").as_bytes());
            }
        }
        Ok(out)
    }
    fn make_folder(&mut self, path: &str) -> Result<(), ()> {
        if !self.parent(path) || self.folders.contains(path) {
            return Err(());
        }
        self.folders.insert(path.into());
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), ()> {
        let gone = self.files.remove(path).is_some() || self.folders.remove(path);
        gone.then_some(()).ok_or(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), ()> {
        let data = self.files.remove(from).ok_or(())?;
        self.write(to, &data)
    }
}

fn home() -> (Disk, Session) {
    let mut disk = Disk::default();
    disk.folders.insert("/home".into());
    // Outside what the session may see.
    disk.files.insert("/hemmelig".into(), b"nei".to_vec());
    (disk, Session::new("/home"))
}

fn run(session: &mut Session, disk: &mut Disk, line: &str) -> String {
    String::from_utf8(session.line(disk, line)).expect("text")
}

#[test]
fn files_folders_pipes_and_redirections() {
    let (mut disk, mut s) = home();
    for line in [
        "mkdir notater",
        "cd notater",
        "echo beta > a.txt",
        "echo alfa >> a.txt",
        "cat a.txt | sort > b.txt",
    ] {
        assert_eq!(run(&mut s, &mut disk, line), "", "{line}");
    }
    assert_eq!(disk.files["/home/notater/b.txt"], b"alfa\nbeta\n");
    assert_eq!(s.prompt(), "bruker@zelqa:~/notater$ ");
    assert_eq!(run(&mut s, &mut disk, "ls"), "a.txt\nb.txt\n");
    assert_eq!(run(&mut s, &mut disk, "grep al b.txt | wc -l"), "1\n");
    assert_eq!(run(&mut s, &mut disk, "pwd"), "/home/notater\n");
    assert_eq!(run(&mut s, &mut disk, "cd"), "");
    assert_eq!(s.prompt(), "bruker@zelqa:~$ ");
    assert_eq!(run(&mut s, &mut disk, "ls"), "notater/\n");
}

#[test]
fn nothing_above_the_root_is_reached() {
    let (mut disk, mut s) = home();
    for path in [
        "/hemmelig",
        "../hemmelig",
        "~/../../hemmelig",
        "a/../../hemmelig",
    ] {
        let said = run(&mut s, &mut disk, &format!("cat {path}"));
        assert!(!said.contains("nei"), "{path}: {said}");
    }
    let _ = run(&mut s, &mut disk, "cd ..");
    assert_eq!(s.prompt(), "bruker@zelqa:~$ ");
    assert!(run(&mut s, &mut disk, "rm /").contains("hjemmemappa"));
    assert!(run(&mut s, &mut disk, "rm ~").contains("hjemmemappa"));
    assert!(disk.folders.contains("/home"));
    let _ = run(&mut s, &mut disk, "echo x > ../../ut");
    assert!(disk.files.contains_key("/home/ut"));
    assert!(!disk.files.contains_key("/ut"));
}

#[test]
fn what_cannot_be_done_is_said() {
    let (mut disk, mut s) = home();
    assert!(run(&mut s, &mut disk, "finnesikke").starts_with("ukjent kommando"));
    assert_eq!(
        run(&mut s, &mut disk, "cat borte"),
        "cat: kan ikke lese borte\n"
    );
    assert_eq!(
        run(&mut s, &mut disk, "echo $(pwd)"),
        "$( støttes ikke ennå\n"
    );
    assert_eq!(run(&mut s, &mut disk, "ls 2>&1"), "2> støttes ikke ennå\n");
    assert_eq!(
        run(&mut s, &mut disk, "ls -x"),
        "ls: valget -x støttes ikke\n"
    );
    assert!(run(&mut s, &mut disk, "cd borte").contains("ingen mappe"));
    assert_eq!(run(&mut s, &mut disk, "| cat"), "syntaksfeil\n");
    assert_eq!(run(&mut s, &mut disk, "echo $?"), "2\n");
    assert_eq!(run(&mut s, &mut disk, "  # bare en merknad"), "");
    assert!(run(&mut s, &mut disk, "hjelp").contains("grep"));
    let long = run(&mut s, &mut disk, "seq 1 100000");
    assert!(long.len() < 70_000 && long.starts_with("… begynnelsen"));
    assert!(long.ends_with("\n100000\n"));
    assert_eq!(
        run(
            &mut s,
            &mut disk,
            "seq 9223372036854775806 9223372036854775807"
        ),
        "9223372036854775806\n9223372036854775807\n"
    );
    let _ = run(&mut s, &mut disk, "a=xxxxxxxx");
    for _ in 0..30 {
        let _ = run(&mut s, &mut disk, "a=\"$a$a\"");
    }
    assert!(run(&mut s, &mut disk, "echo $a").len() <= 4097);
}

#[test]
fn variables_are_kept_between_lines() {
    let (mut disk, mut s) = home();
    assert_eq!(run(&mut s, &mut disk, "navn=verden"), "");
    assert_eq!(run(&mut s, &mut disk, "echo hei $navn"), "hei verden\n");
    assert_eq!(run(&mut s, &mut disk, "echo $HOME"), "/home\n");
}

#[test]
fn a_chosen_name_stands_in_the_prompt_and_is_remembered() {
    let (mut disk, mut s) = home();
    assert_eq!(run(&mut s, &mut disk, "whoami"), "bruker\n");
    assert_eq!(run(&mut s, &mut disk, "navn Åse"), "");
    assert_eq!(s.prompt(), "Åse@zelqa:~$ ");
    let mut again = Session::new("/home");
    again.load(&mut disk);
    assert_eq!(again.prompt(), "Åse@zelqa:~$ ");
    // What would break the prompt is refused, also when it lies in the file.
    assert!(run(&mut s, &mut disk, "navn 'to ord'").contains("bare bokstaver"));
    disk.files.insert("/home/.navn".into(), b"a b\n".to_vec());
    let mut third = Session::new("/home");
    third.load(&mut disk);
    assert_eq!(third.prompt(), "bruker@zelqa:~$ ");
}

#[test]
fn several_commands_stand_on_one_line() {
    let (mut disk, mut s) = home();
    assert_eq!(
        run(&mut s, &mut disk, "echo a; echo 'b; && c'"),
        "a\nb; && c\n"
    );
    assert_eq!(run(&mut s, &mut disk, "mkdir x && cd x"), "");
    assert_eq!(s.prompt(), "bruker@zelqa:~/x$ ");
    assert_eq!(run(&mut s, &mut disk, "false && echo nei"), "");
    assert_eq!(run(&mut s, &mut disk, "false || echo ja"), "ja\n");
    assert_eq!(run(&mut s, &mut disk, "true || echo nei; echo så"), "så\n");
}

#[test]
fn norwegian_letters_are_letters() {
    let (mut disk, mut s) = home();
    for (line, said) in [
        ("printf 'blåbær\\n'", "blåbær\n"),
        ("echo blåbær | rev", "ræbålb\n"),
        ("echo blåbær | tr åæ ae", "blaber\n"),
        ("echo blåbær | cut -c 3", "å\n"),
        ("echo b > f; echo a >> f; sort -r f", "b\na\n"),
        ("head -n1 f; tail -1 f", "b\na\n"),
    ] {
        assert_eq!(run(&mut s, &mut disk, line), said, "{line}");
    }
}

#[test]
fn the_usual_forms_of_the_file_commands_work() {
    let (mut disk, mut s) = home();
    for line in [
        "mkdir -p a/b/c d",
        "echo Hei > f.txt",
        "cp f.txt a/b",
        "mv f.txt d",
    ] {
        assert_eq!(run(&mut s, &mut disk, line), "", "{line}");
    }
    assert!(disk.folders.contains("/home/a/b/c"));
    assert!(!disk.folders.iter().any(|f| f.contains("-p")));
    assert_eq!(disk.files["/home/a/b/f.txt"], b"Hei\n");
    assert_eq!(disk.files["/home/d/f.txt"], b"Hei\n");
    assert_eq!(run(&mut s, &mut disk, "grep -i hei a/b/f.txt"), "Hei\n");
    disk.files.insert("/home/.skjult".into(), b"x".to_vec());
    assert_eq!(run(&mut s, &mut disk, "ls"), "a/\nd/\n");
    assert!(run(&mut s, &mut disk, "ls -a").contains(".skjult"));
    assert_eq!(run(&mut s, &mut disk, "ls -l d"), "       4  f.txt\n");
    assert_eq!(run(&mut s, &mut disk, "rm -rf a finnesikke"), "");
    assert!(!disk.folders.iter().any(|f| f.starts_with("/home/a")));
    for line in ["rm -r .", "rm -rf ~", "rm -r /", "cd d; rm -r .."] {
        assert!(
            run(&mut s, &mut disk, line).contains("hjemmemappa"),
            "{line}"
        );
    }
    assert!(disk.files.contains_key("/home/d/f.txt"));
    assert_eq!(run(&mut s, &mut disk, "clear; echo x"), "\x0cx\n");
}

#[test]
fn tab_writes_out_what_is_certain_and_names_the_rest() {
    let (mut disk, mut s) = home();
    let _ = run(
        &mut s,
        &mut disk,
        "mkdir notater; touch notat.txt blåbær blåveis",
    );
    let mut tab = |line: &str| s.complete(&mut disk, line);
    assert_eq!(tab("ec"), ("echo ".into(), vec![]));
    assert_eq!(tab("cat notat."), ("cat notat.txt ".into(), vec![]));
    assert_eq!(tab("cd notate"), ("cd notater/".into(), vec![]));
    assert_eq!(tab("cat bl"), ("cat blå".into(), vec![]));
    let both = vec!["blåbær".to_string(), "blåveis".to_string()];
    assert_eq!(tab("cat blå"), ("cat blå".into(), both));
    assert_eq!(tab("cat finnesikke"), ("cat finnesikke".into(), vec![]));
}

#[test]
fn what_a_file_holds_is_never_a_signal_to_the_terminal() {
    let (mut disk, mut s) = home();
    disk.files
        .insert("/home/x".into(), b"\x01rm x\x01\x0c\x1b[2J\ta\n".to_vec());
    assert_eq!(run(&mut s, &mut disk, "cat x"), "rm x[2J    a\n");
    // The file itself is copied as it is.
    let _ = run(&mut s, &mut disk, "cat x > y");
    assert_eq!(disk.files["/home/y"], disk.files["/home/x"]);
}

#[test]
fn patterns_stand_for_the_names_that_fit() {
    let (mut disk, mut s) = home();
    let _ = run(
        &mut s,
        &mut disk,
        "mkdir m; touch b.txt a.txt c.md m/d.txt .skjult",
    );
    assert_eq!(run(&mut s, &mut disk, "echo *.txt"), "a.txt b.txt\n");
    assert_eq!(run(&mut s, &mut disk, "echo '*.txt' \"?\""), "*.txt ?\n");
    assert_eq!(
        run(&mut s, &mut disk, "echo m/?.txt ingen*"),
        "m/d.txt ingen*\n"
    );
    assert_eq!(run(&mut s, &mut disk, "echo *"), "a.txt b.txt c.md m\n");
    assert_eq!(run(&mut s, &mut disk, "ls c.md"), "c.md\n");
    assert_eq!(run(&mut s, &mut disk, "ls *.txt"), "a.txt\nb.txt\n");
    assert_eq!(run(&mut s, &mut disk, "rm *.txt; ls"), "m/\nc.md\n");
    let _ = run(&mut s, &mut disk, "cd m; cd -");
    assert_eq!(s.prompt(), "bruker@zelqa:~$ ");
    assert!(run(&mut s, &mut disk, "history").contains("cd m; cd -"));
    assert!(run(&mut s, &mut disk, "A=1 echo").contains("bare én verdi"));
}

#[test]
fn names_with_spaces_are_completed_and_read() {
    let (mut disk, mut s) = home();
    disk.files
        .insert("/home/min fil.txt".into(), b"hei\n".to_vec());
    let (line, _) = s.complete(&mut disk, "cat min");
    assert_eq!(line, "cat min\\ fil.txt ");
    assert_eq!(run(&mut s, &mut disk, &line), "hei\n");
    assert_eq!(s.complete(&mut disk, "cat min\\ f").0, line);
    assert_eq!(run(&mut s, &mut disk, "cat 'min fil.txt'"), "hei\n");
}

#[test]
fn every_file_named_is_used() {
    let (mut disk, mut s) = home();
    let _ = run(
        &mut s,
        &mut disk,
        "echo alfa > f; echo beta > g; mkdir m; echo alfa > m/h",
    );
    for (line, said) in [
        ("grep a f g", "f:alfa\ng:beta\n"),
        ("grep -n alfa f", "1:alfa\n"),
        ("grep -r alfa m", "m/h:alfa\n"),
        ("head -n 1 f g", "==> f <==\nalfa\n\n==> g <==\nbeta\n"),
        ("wc -l f g", "1 f\n1 g\n"),
        ("wc f", "1 1 5 f\n"),
        ("seq 3", "1\n2\n3\n"),
        ("echo ~ '~' a~", "/home ~ a~\n"),
        ("echo -e 'a\\tb'", "a    b\n"),
        ("echo hei # og ikke mer", "hei\n"),
        ("echo '# her' a#b", "# her a#b\n"),
        ("echo 10 > n; echo 9 >> n; sort -n n", "9\n10\n"),
        ("ls -ltr m", "       5  h\n"),
        ("ls -lh m", "       5  h\n"),
        ("cp -r m k; cat k/h", "alfa\n"),
    ] {
        assert_eq!(run(&mut s, &mut disk, line), said, "{line}");
    }
    assert!(run(&mut s, &mut disk, "echo 'uferdig").contains("lukkes"));
    let _ = run(&mut s, &mut disk, "cd k; rm -r ../k");
    assert_eq!(s.prompt(), "bruker@zelqa:~$ ");
}

/// Every file on the disk, to see that nothing has changed.
fn all(disk: &Disk) -> Vec<(String, Vec<u8>)> {
    disk.files
        .iter()
        .map(|(a, b)| (a.clone(), b.clone()))
        .collect()
}

#[test]
fn nothing_is_lost_that_was_not_asked_to_go() {
    let (mut disk, mut s) = home();
    let _ = run(
        &mut s,
        &mut disk,
        "mkdir m; echo a > a; echo v > v; echo r > m/r; cd m; echo b > a",
    );
    let before = all(&disk);
    for line in [
        "rm -r $TOMT",
        "rm -r \"$TOMT\"",
        "rm \"\"",
        "cp -r \"\" x",
        "echo '>' v",
        "cat '>' ../v",
        "sort \">\" ../v",
        "tail \\> ../v",
        "rm -rf .",
        "rm -r ..",
        "rm -r ../m/.",
        "mv a a",
        "mv a ./a",
        "cp a a",
        "mv a nymappe/",
        "mv ../v/ r",
        "echo ny > ?",
        "echo hei 2> r",
        "tee -x r",
        "mv a r x",
        "cp -r ../m ../m/inn",
        "echo x > r && echo 'uferdig",
        "echo x > r; &",
        "rm -rf $PWD/nei",
        "echo ny > $PWD/a/b",
        "rm -rf ${B:-proj}/*",
        "rm -rf ${B%.x}",
        "export B=proj; readit; rm -rf $B/*",
        "rm -rf $B/*",
        "mv $B/r x",
        "echo y > $B/r",
        "echo x > r/",
        "echo x | tee r/",
        "rm -f ../m",
        "[ -d x ] || rm r",
        "cp -r ../m ./../m/dit",
        "touch f{1..3}",
    ] {
        let _ = run(&mut s, &mut disk, line);
        assert_eq!(all(&disk), before, "{line}");
    }
    assert!(disk.folders.contains("/home/m"));
}

#[test]
fn what_is_quoted_is_only_letters() {
    let (mut disk, mut s) = home();
    for (line, said) in [
        ("echo '>' f", "> f\n"),
        ("echo \"a;b\" '|' \\&\\& '*'", "a;b | && *\n"),
        ("x='* >'; echo $x \"$x\"", "* > * >\n"),
        ("echo $TOMT slutt", "slutt\n"),
        ("echo a'b c'd", "ab cd\n"),
        ("y=$x; echo \"$y\"", "* >\n"),
        ("false; echo $?", "1\n"),
    ] {
        assert_eq!(run(&mut s, &mut disk, line), said, "{line}");
    }
    assert!(!disk.files.contains_key("/home/f"));
}

#[test]
fn the_text_commands_do_what_their_names_say() {
    let (mut disk, mut s) = home();
    let _ = run(&mut s, &mut disk, "printf 'abc\\nbab\\n' > f");
    for (line, said) in [
        ("tr a-z A-Z < f", "ABC\nBAB\n"),
        ("tr -d b < f", "ac\na\n"),
        ("cut -c 3 f", "c\nb\n"),
        ("cut -c 2- f", "bc\nab\n"),
        ("printf '%s=%d\\n' a 1 b 2", "a=1\nb=2\n"),
        ("seq 1 2 7", "1\n3\n5\n7\n"),
        ("grep '^a' f", "abc\n"),
        ("grep 'b$' f", "bab\n"),
        ("echo x | tee -a f > /dev; cat f", "abc\nbab\nx\n"),
        ("touch p q; mkdir d; cp p q d; ls d", "p\nq\n"),
    ] {
        assert_eq!(run(&mut s, &mut disk, line), said, "{line}");
    }
    for (line, said) in [
        ("grep 'a*' f", "kunne ikke"),
        ("mkdir {a,b}", "støttes ikke"),
        ("ed f", "Editor"),
        ("cat -n f", "valget -n støttes ikke"),
    ] {
        let got = run(&mut s, &mut disk, line);
        assert!(got.contains(said), "{line}: {got}");
    }
}

#[test]
fn the_folder_one_is_in_and_what_is_set_follow_along() {
    let (mut disk, mut s) = home();
    let _ = run(
        &mut s,
        &mut disk,
        "mkdir p; echo ute > ute; cd p; touch a b",
    );
    assert_eq!(
        run(&mut s, &mut disk, "echo $PWD ${OLDPWD}"),
        "/home/p /home\n"
    );
    assert_eq!(
        run(&mut s, &mut disk, "rm -rf $PWD/*; ls -a; cat ../ute"),
        "ute\n"
    );
    assert_eq!(
        run(
            &mut s,
            &mut disk,
            "export B=hei; echo $B; unset B; echo $B."
        ),
        "hei\n.\n"
    );
    let _ = run(&mut s, &mut disk, "cd .. | cat");
    assert_eq!(s.prompt(), "bruker@zelqa:~/p$ ");
    let _ = run(&mut s, &mut disk, "cd ~; mkdir t; touch fil");
    assert_eq!(run(&mut s, &mut disk, "echo */"), "p/ t/\n");
    assert!(run(&mut s, &mut disk, "wc p").contains("er en mappe"));
    assert!(run(&mut s, &mut disk, "cp -r p p/inn").contains("inn i seg selv"));
    assert!(!run(&mut s, &mut disk, "cp -r borte x").contains("valget"));
    assert!(!run(&mut s, &mut disk, "ls -l t fil").contains('?'));
    assert_eq!(run(&mut s, &mut disk, "rmdir t; ls"), "p/\nfil\nute\n");
}
