// SPDX-License-Identifier: Apache-2.0
//! The scripts in `testdata/` say the same here as in Node, which made the `.txt` beside
//! each with `testdata/oracle.cjs`; and nothing a script does brings the machine down.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use super::{Fault, Host, Text, Value, Vm};

#[derive(Default, Clone)]
struct Said(Rc<RefCell<Vec<String>>>);

impl Host for Said {
    fn now(&mut self) -> f64 {
        1_798_398_309_007.0
    }
    fn say(&mut self, _: &str, text: &str) {
        self.0.borrow_mut().push(text.to_string());
    }
}

/// What a script says, with the last line for how it fell, if it did. In a thread with
/// no more stack than the apps have.
fn run_with(src: &str, set: fn(&mut Vm)) -> String {
    let src = src.to_string();
    let thread = std::thread::Builder::new()
        .stack_size(4 << 20)
        .spawn(move || {
            let said = Said::default();
            let mut vm = Vm::new(Box::new(said.clone()));
            set(&mut vm);
            let got = vm.run_script(&src, "test.js").and_then(|_| vm.run_jobs());
            let mut out = said.0.borrow().join("\n");
            match got {
                Ok(()) => {}
                Err(Fault::Throw(v) | Fault::Return(v)) => {
                    out += &format!("\nUncaught {}", super::inspect(&mut vm, &v, 0));
                }
                Err(Fault::Stop(why)) => out += &format!("\nStopped: {why}"),
            }
            out
        });
    thread.expect("a thread").join().expect("the machine fell")
}

fn run(src: &str) -> String {
    run_with(src, |vm| vm.fuel = 200_000_000)
}

#[track_caller]
fn same(src: &str, want: &str) {
    let got = run(src);
    let mut lines = got.lines();
    for (n, want) in want.lines().enumerate() {
        assert_eq!(lines.next(), Some(want), "line {}", n + 1);
    }
    assert_eq!(lines.next(), None);
}

macro_rules! as_in_node {
    ($($name:ident)*) => {$(
        #[test]
        fn $name() {
            same(
                include_str!(concat!("../testdata/", stringify!($name), ".js")),
                include_str!(concat!("../testdata/", stringify!($name), ".txt")),
            );
        }
    )*};
}

as_in_node! { basics objects lists texts later with letters rounds }

#[test]
fn a_script_that_never_ends_is_stopped() {
    let few: fn(&mut Vm) = |vm| vm.fuel = 100_000;
    for src in [
        "for (;;);",
        "while (true) { try { throw 1 } catch {} }",
        "const f = () => Promise.resolve().then(f); f();",
        "[].fill.call({ length: 2 ** 40 }, 1)",
        "Array.from({ [Symbol.iterator]: () => ({ next: () => ({}) }) })",
    ] {
        let said = run_with(src, few);
        assert!(
            said.ends_with("Stopped: script took too long"),
            "{src}: {said}"
        );
    }
}

#[test]
fn a_script_that_takes_all_the_memory_is_stopped() {
    let small: fn(&mut Vm) = |vm| vm.room = 20 << 20;
    for src in [
        "const a = []; for (;;) a.push([1, 2, 3]);",
        "let s = 'x'; for (;;) s += s + 'y';",
        "const m = new Map(); for (let i = 0; ; i++) m.set(i, 'n' + i);",
        "new Array(1e9)",
        "const a = []; for (;;) a.push(new Uint8Array(1e6));",
        "'x'.repeat(5e8)",
    ] {
        let said = run_with(src, small);
        assert!(
            said.contains("too much memory") || said.contains("RangeError"),
            "{src}: {said}"
        );
    }
    // What is let go of is not counted.
    let src = "for (let i = 0; i < 3e5; i++) { const a = [i, 'n' + i, { i }]; } console.log('ok')";
    assert_eq!(run_with(src, small), "ok");
}

#[test]
fn what_calls_itself_too_deeply_is_told_so() {
    let src = "
        const say = f => { try { console.log(f()); } catch (e) { console.log(e.name); } };
        let n = 0;
        const own = () => { n++; own(); }, through = () => [1].forEach(through);
        say(own); console.log(n > 1000); say(through);
        let deep = []; for (let i = 0; i < 5000; i++) deep = [deep];
        say(() => JSON.stringify(deep).length); say(() => JSON.parse('['.repeat(9999)));
        for (const [a, b] of ['()', '[]', ['{a:', '}'], ['a=>{', '}'], ['`${', '}`'], ['!', ''], ['a?b:', ''], ['new ', '']]) {
            say(() => (Function(a.repeat(80) + '1' + b.repeat(80)), 'read'));
            say(() => Function(a.repeat(20000) + '1' + b.repeat(20000)));
        }
        say(() => /(a*)*b/.test('a'.repeat(60)));
        say(() => new RegExp('('.repeat(9999) + ')'.repeat(9999)));";
    let said = run(src);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(
        lines[..5],
        [
            "RangeError",
            "true",
            "RangeError",
            "RangeError",
            "RangeError"
        ]
    );
    for pair in lines[5..21].chunks(2) {
        assert!(pair[0] == "read" || pair[0] == "SyntaxError", "{said}");
        assert!(
            pair[1] == "SyntaxError" || pair[1] == "RangeError",
            "{said}"
        );
    }
    assert_eq!(lines.len(), 23, "{said}");
}

#[test]
fn what_is_held_only_by_what_is_running_is_not_let_go() {
    // Much is made and thrown away while something else is kept in all the ways there are.
    let src = "
        const junk = () => { for (let i = 0; i < 40000; i++) ({ i }); };
        const kept = new Map([[1, { a: [1, 2] }]]), weak = new WeakMap(), key = {};
        weak.set(key, { w: 'here' });
        const add = x => () => { junk(); return x.v; };
        function* gen() { const own = { v: 'gen' }; junk(); yield own.v; junk(); yield own.v + 2; }
        const g = gen();
        const all = [3, 1, 2].map(v => { junk(); return { v }; }).sort((a, b) => { junk(); return a.v - b.v; });
        const { a: [, two] } = (junk(), kept.get(1));
        console.log(add({ v: 'closed' })(), g.next().value, g.next().value, JSON.stringify(all), two, weak.get(key).w);
        const p = new Promise(r => { const v = { v: 'late' }; queueMicrotask(() => { junk(); r(v); }); });
        p.then(v => { junk(); console.log(v.v, 'x'.replace(/x/, () => { junk(); return 'y'; })); });
        const o = { get late() { junk(); return { z: 1 }; } }; console.log({ ...o }.late.z, `${{ toString() { junk(); return 'str'; } }}`);";
    assert_eq!(
        run(src),
        "closed gen gen2 [{\"v\":1},{\"v\":2},{\"v\":3}] 2 here\n1 str\nlate y"
    );
}

#[test]
fn broken_scripts_are_refused_and_never_fall() {
    let whole = include_str!("../testdata/objects.js");
    // Cut off, and with one letter taken away, in many places.
    let ends = (0..whole.len())
        .step_by(61)
        .filter(|&n| whole.is_char_boundary(n));
    for at in ends {
        let (before, after) = whole.split_at(at);
        let mut vm = Vm::new(Box::new(Said::default()));
        vm.fuel = 20_000;
        vm.run_script(before, "cut.js").ok();
        let mut rest = after.chars();
        rest.next();
        let mut vm = Vm::new(Box::new(Said::default()));
        vm.fuel = 20_000;
        vm.run_script(&format!("{before}{}", rest.as_str()), "less.js")
            .ok();
    }
}

#[test]
fn an_error_says_where_it_came_from() {
    let said = run("\n\nfunction a() {\n  null.b;\n}\na();");
    let first: Vec<&str> = said.lines().collect();
    assert!(
        first[1].contains("Cannot read properties of null (reading 'b')"),
        "{said}"
    );
    assert!(first[2].contains("a (test.js:4:"), "{said}");
    let said = run("let x = ;");
    assert!(
        said.contains("SyntaxError") && said.contains("test.js:1:"),
        "{said}"
    );
}

#[test]
fn modules_are_tied_together_and_run_once_each_in_order() {
    let said = Said::default();
    let mut vm = Vm::new(Box::new(said.clone()));
    let all = [
        ("main", "import d, { n, up as raise } from 'part'; import * as all from 'part'; import 'side';
                  console.log(d(), n, Object.keys(all).join()); raise(); console.log(n, all.n);
                  export { n as again } from 'part'; console.log((await Promise.resolve(import.meta.url)));"),
        ("part", "import 'side'; export let n = 1; export const up = () => { n++; };
                  export default function () { return 'def'; } console.log('part');"),
        ("side", "console.log('side');"),
    ];
    for (name, src) in all {
        vm.add_module(&Text::from(name), src).expect(name);
    }
    let at = vm.find_module(&Text::from("main")).expect("main");
    vm.run_module(at, &|_, name| name.clone()).expect("tied");
    vm.run_jobs().expect("run");
    assert_eq!(
        said.0.borrow().join("\n"),
        "side\npart\ndef 1 default,n,up\n2 2\nmain"
    );
    let v = vm.run_script("1 + 1", "s").expect("a value");
    assert!(matches!(v, Value::Num(2.0)));
}

#[test]
fn words_are_put_in_the_order_of_their_language() {
    let said = run(
        "const all = ['z', 'å', 'a', 'ä', 'Z', 'ø', 'æ', 'ö', 'a\\u030a', '10', '2', 'aa', 'é', 'e'];\
         for (const l of ['nb', 'sv', 'de']) console.log(all.toSorted(new Intl.Collator(l, { numeric: true }).compare).join(' '));\
         console.log(all.toSorted((x, y) => x.localeCompare(y)).join(' '));\
         console.log('A'.localeCompare('a', 'nb', { caseFirst: 'upper' }), 'å'.localeCompare('a\\u030a'));",
    );
    let all: Vec<&str> = said.lines().collect();
    assert_eq!(all[0], "2 10 a aa e é z Z æ ä ø ö å a\u{30a}");
    assert_eq!(all[1], "2 10 a aa e é z Z å a\u{30a} ä æ ö ø");
    assert_eq!(all[2], "2 10 a å a\u{30a} ä aa æ e é ö ø z Z");
    assert_eq!(all[3], "10 2 a aa e é z Z æ ä ø ö å a\u{30a}");
    assert_eq!(all[4], "-1 0");
}

#[test]
fn what_is_known_of_languages_is_not_read_before_it_is_asked_for() {
    let mut vm = Vm::new(Box::new(Said::default()));
    vm.run_script("1 + 1", "s").expect("a value");
    assert!(vm.intl.is_none());
    vm.run_script("globalThis.Intl = { mine: 1 }; (5).toFixed(1)", "s")
        .expect("a value");
    assert!(vm.intl.is_none());
    let v = vm
        .run_script("Intl.mine + (1234.5).toLocaleString('en')", "s")
        .expect("a value");
    assert_eq!(vm.to_string(&v).expect("words"), "11,234.5");
}
