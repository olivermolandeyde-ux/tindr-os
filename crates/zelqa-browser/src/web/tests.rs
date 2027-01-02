// SPDX-License-Identifier: Apache-2.0

use super::dom::Dom;
use super::fields;
use super::fields::Fields;
use super::out::show_filled;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use std::time::Instant;

use super::boxes::PLAIN;
use super::out::{Shown, show, show_with, words};
use super::pictures::{Pictures, Pix};
use super::sheet::{Sheets, split_top};
use super::value::{Ink, Len, Names, Units, filled, ink, length};
use crate::html::parse_page;
use crate::layout::{Action, Paint, PxRect, Round, Stroke};
use zelqa_design::Color;

/// The page of `body` with `css`, for a window of 800 by 600.
fn page(css: &str, body: &str) -> Shown {
    sized(css, body, 800)
}

fn sized(css: &str, body: &str, wide: i32) -> Shown {
    let mut sheets = Sheets::default();
    sheets.add("body { margin: 0 }");
    sheets.add(css);
    let html = format!("<!doctype html><html><body>{body}</body></html>");
    let mut doc = parse_page(&html);
    numbered(&mut doc.root, &mut 0);
    show(&doc.root, &sheets, wide, 600)
}

/// Gives every element a number, as scripts do, so that it can be told where it stands.
fn numbered(el: &mut crate::html::Element, next: &mut u32) {
    *next += 1;
    el.key = *next;
    for child in &mut el.children {
        if let crate::html::Node::Element(el) = child {
            numbered(el, next);
        }
    }
}

/// The boxes with this colour, in the order they are painted.
fn boxes(shown: &Shown, hex: &str) -> Vec<(i32, i32, i32, i32)> {
    let want = ink(hex, Ink::BLACK).expect("a colour");
    let each = shown.layout.paints.iter().filter_map(|p| match p {
        Paint::Box { rect, fill, .. } => {
            let (c, a) = *fill;
            let same = (c.r, c.g, c.b, a) == (want.r, want.g, want.b, want.a);
            same.then_some((rect.x, rect.y, rect.w, rect.h))
        }
        _ => None,
    });
    each.collect()
}

fn one(shown: &Shown, hex: &str) -> (i32, i32, i32, i32) {
    let all = boxes(shown, hex);
    assert_eq!(all.len(), 1, "{hex}: {all:?}");
    all[0]
}

/// Where the words `text` begin, and the line they stand on.
fn at(shown: &Shown, text: &str) -> (i32, i32) {
    let found = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Text {
            text: t,
            x,
            baseline,
            ..
        } if t.trim() == text => Some((*x, *baseline)),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no {text:?} in {:?}", words(&shown.layout)))
}

const RED: &str = "#fe0000";
const BLUE: &str = "#0000fe";
const GREEN: &str = "#00fe00";

const UNITS: Units = Units {
    em: 20.0,
    rem: 16.0,
    wide: 1000.0,
    high: 600.0,
    held: 800.0,
    zero: 8.0,
    line: 20.0,
};

#[test]
fn lengths_are_read_with_their_sums() {
    let px = |text: &str, whole: i32| length(text, &UNITS).map(|l| l.of(whole));
    for (text, whole, want) in [
        ("12px", 0, 12),
        ("1.5em", 0, 30),
        ("2rem", 0, 32),
        ("50%", 300, 150),
        ("10vw", 0, 100),
        ("50vh", 0, 300),
        ("-4px", 0, -4),
        ("calc(100% - 2 * 16px)", 200, 168),
        ("calc((100% - 20px) / 3)", 320, 100),
        ("min(100%, 1040px)", 2000, 1040),
        ("min(100% - 2rem, 500px)", 400, 368),
        ("clamp(16px, 3vw, 24px)", 0, 24),
        ("max(10px, 5%)", 1000, 50),
        ("calc(1px + min(10%, 30px))", 100, 11),
        ("env(safe-area-inset-top, 8px)", 0, 8),
        ("0", 0, 0),
    ] {
        assert_eq!(px(text, whole), Some(want), "{text}");
    }
    for text in [
        "12",
        "px",
        "calc(1px +)",
        "calc(",
        "1px 2px",
        "foo(1px)",
        "",
        "calc(1px * 1px)",
    ] {
        assert_eq!(length(text, &UNITS), None, "{text}");
    }
    assert_eq!(length("auto", &UNITS), Some(Len::Auto));
}

#[test]
fn colours_of_every_kind_are_read() {
    let near = |text: &str, want: (u8, u8, u8, u8)| {
        let got = ink(text, Ink::rgba(1, 2, 3, 255)).unwrap_or_else(|| panic!("{text}"));
        let far = |a: u8, b: u8| a.abs_diff(b) > 1;
        let off =
            far(got.r, want.0) || far(got.g, want.1) || far(got.b, want.2) || far(got.a, want.3);
        assert!(!off, "{text}: {got:?}, not {want:?}");
    };
    near("#f0a", (255, 0, 170, 255));
    near("#11223380", (17, 34, 51, 128));
    near("rebeccapurple", (102, 51, 153, 255));
    near("rgb(10, 20, 30)", (10, 20, 30, 255));
    near("rgb(10 20 30 / 50%)", (10, 20, 30, 128));
    near("rgba(10,20,30,.5)", (10, 20, 30, 128));
    near("hsl(120, 100%, 25%)", (0, 128, 0, 255));
    near("hsl(210deg 50% 40%)", (51, 102, 153, 255));
    // The numbers CSS Color 4 gives for these two.
    near("oklch(62.796% 0.25768 29.234)", (255, 0, 0, 255));
    near("oklch(0.452 0.313 264.05)", (0, 0, 255, 255));
    near("oklab(100% 0 0)", (255, 255, 255, 255));
    // As a large newspaper writes its red beside `#d00`.
    near("lab(47.0865% 72.533 62.7288)", (221, 0, 0, 255));
    near("lab(100% 0 0)", (255, 255, 255, 255));
    near("lab(0 0 0 / 50%)", (0, 0, 0, 128));
    near("lch(47.0865% 95.89 40.85)", (221, 0, 0, 255));
    near("color-mix(in srgb, #000 50%, white)", (128, 128, 128, 255));
    near("currentColor", (1, 2, 3, 255));
    near("transparent", (0, 0, 0, 0));
    for text in [
        "#12",
        "#ggg",
        "notacolour",
        "rgb(1,2)",
        "rgb(",
        "hsl()",
        "#ø",
        "color-mix()",
    ] {
        assert_eq!(ink(text, Ink::BLACK), None, "{text}");
    }
}

#[test]
fn names_stand_for_what_they_were_given() {
    let mut names = Names::new();
    for (name, value) in [
        ("--a", "1px"),
        ("--b", "var(--a) solid"),
        ("--ring", "var(--ring)"),
    ] {
        names.insert(name.to_string(), value.to_string());
    }
    let is = |text: &str| filled(text, &names);
    assert_eq!(is("var(--b) red").as_deref(), Some("1px solid red"));
    assert_eq!(is("var(--c, var(--a))").as_deref(), Some("1px"));
    assert_eq!(
        is("var(--c, rgb(1, 2, 3))").as_deref(),
        Some("rgb(1, 2, 3)")
    );
    assert_eq!(is("var(--c)"), None);
    assert_eq!(is("var(--ring)"), None);
    // Each twice the one before: there is an end to it.
    for n in 0..60 {
        let twice = format!("var(--x{0})var(--x{0})", n + 1);
        names.insert(format!("--x{n}"), twice);
    }
    names.insert("--x60".to_string(), String::new());
    assert_eq!(filled("var(--x0)", &names), None);
}

#[test]
fn selectors_find_what_they_say_and_nothing_else() {
    let body = "<nav id=n class='a b'><ul><li>1</li><li class=on>2</li><li>3</li></ul></nav>\
                <p lang=nb-NO data-x='en to'>4</p><p>5</p><div><p>6</p></div><a href=/x>7</a><a>8</a>";
    let red = |selector: &str| -> String {
        let shown = page(
            &format!("{selector} {{ color: {RED} }} a {{ color: #000 }}"),
            body,
        );
        let each = shown.layout.paints.iter().filter_map(|p| match p {
            Paint::Text { text, color, .. } if color.r == 0xfe => Some(text.trim()),
            _ => None,
        });
        each.filter(|t| *t != "•").collect()
    };
    for (selector, want) in [
        ("#n li", "123"),
        ("nav.a.b > ul > li.on", "2"),
        ("nav > li", ""),
        ("li + li", "23"),
        ("li.on ~ li", "3"),
        ("li:first-child", "1"),
        ("li:last-child", "3"),
        ("li:nth-child(2n + 1)", "13"),
        ("li:nth-child(even)", "2"),
        ("li:nth-last-child(-n+2)", "23"),
        ("li:not(.on)", "13"),
        ("li:not(.on, :first-child)", "3"),
        (":is(nav, div) :where(li, p)", "1236"),
        ("p:first-of-type", "46"),
        ("p:only-child", "6"),
        ("[lang|=nb]", "4"),
        ("[data-x~=to]", "4"),
        ("[data-x^='en'][data-x$=\"to\"][data-x*=' ']", "4"),
        ("p[DATA-X]", "4"),
        ("div:has(p)", "6"),
        ("li:hover, p:focus", ""),
        ("BODY > P", "45"),
        ("li:unknown(3)", ""),
        ("p::selection", ""),
    ] {
        assert_eq!(red(selector), want, "{selector}");
    }
    // Links have a colour of their own from the start.
    let shown = page(
        &format!("a:link {{ color: {RED} }} a:any-link.x {{ color: #000 }}"),
        body,
    );
    let seven = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Text { text, color, .. } if text == "7" => Some(color.r),
        _ => None,
    });
    assert_eq!(seven, Some(0xfe));
}

/// The colour of the first words on the page.
fn color(css: &str, body: &str) -> String {
    let shown = page(css, body);
    let found = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Text { color, text, .. } if !text.trim().is_empty() => Some(*color),
        _ => None,
    });
    let c = found.expect("words");
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

#[test]
fn what_counts_most_wins() {
    let p = "<p class=c id=i>x</p>";
    assert_eq!(color("p { color: #111 } p { color: #222 }", p), "#222222");
    assert_eq!(color(".c { color: #111 } p { color: #222 }", p), "#111111");
    assert_eq!(
        color("#i { color: #111 } p.c { color: #222 }", p),
        "#111111"
    );
    assert_eq!(
        color("p { color: #111 !important } #i { color: #222 }", p),
        "#111111"
    );
    assert_eq!(
        color("p { color: #111 }", "<p style='color:#333'>x</p>"),
        "#333333"
    );
    let own = "<p style='color:#333'>x</p>";
    assert_eq!(color("p { color: #111 !important }", own), "#111111");
    // Layers in the order they are named, and what is in none over them all.
    let layers = "@layer a, b; @layer b { p { color: #222 } } @layer a { p.c { color: #111 } }";
    assert_eq!(color(layers, p), "#222222");
    assert_eq!(
        color(&format!("p {{ color: #444 }} {layers}"), p),
        "#444444"
    );
    // Rules inside rules, and names that are used before they are said.
    let nested = "body { p { color: #111; &.c { color: var(--x) } } } :root { --x: #555 }";
    assert_eq!(color(nested, p), "#555555");
    // What cannot be read leaves what was there.
    assert_eq!(color("p { color: #111; color: nonsense(1) }", p), "#111111");
    assert_eq!(
        color("p { color: #111 } p { color: var(--no) }", p),
        "#111111"
    );
    // Something broken does not take the rest with it.
    assert_eq!(color("%% { } p { colo } } p { color: #111 }", p), "#111111");
    assert_eq!(
        color("@supports (display: grid) { p { color: #111 } }", p),
        "#111111"
    );
}

#[test]
fn what_is_not_css_is_passed_over_and_the_rule_with_it_when_it_is_in_a_selector() {
    let p = "<p>x</p>";
    // The last one that is valid counts.
    let css = "p { color: #111; color: rgb(1, 2); color: 12px; color: }";
    assert_eq!(color(css, p), "#111111");
    // A selector that nobody knows takes the whole rule.
    let css = "p { color: #111 } p, p:-moz-only-here { color: #222 } p, p::finnes { color: #333 }";
    assert_eq!(color(css, p), "#111111");
    // But not in `:is()`, and not where it is one of a browser's own.
    let css = "p { color: #111 } :is(p, p:finnes) { color: #222 }";
    assert_eq!(color(css, p), "#222222");
    let css = "p { color: #111 } p, p::-webkit-scrollbar { color: #222 }";
    assert_eq!(color(css, p), "#222222");
    // Asked what can be done, the page is told the truth.
    let css = "p { color: #111 } @supports not (display: boks) { p { color: #333 } }\
               @supports (anchor-name: --a) { p { color: #222 } }";
    assert_eq!(color(css, p), "#333333");
    // Also where the part that is read could be made something of.
    let css = "div { height: 10px; background: #0000fe; width: 30px; width: 40px 50px }";
    assert_eq!(one(&page(css, "<div></div>"), BLUE).2, 30);
    let css = "div { height: 10px; background: #0000fe; width: 30px; width: -40px }";
    assert_eq!(one(&page(css, "<div></div>"), BLUE).2, 30);
}

#[test]
fn lines_are_as_high_as_in_other_browsers() {
    let high = |css: &str, html: &str| page(css, html).layout.height;
    // What goes over and under the letters is whole pixels each: 16 and 4.
    assert_eq!(high("", "x"), 20);
    // An empty part of a line is as high as its letters, but makes no line by itself.
    assert_eq!(high("i { font-size: 32px }", "x<i></i>"), 39);
    assert_eq!(
        high("i { font-size: 32px }", "<i></i>"),
        1,
        "a page has a height"
    );
    // And so is one that goes on from the line before.
    let css = "body { width: 40px } i { line-height: 50px } u { line-height: 10px }";
    assert_eq!(high(css, "<i>aaaa <u>bbbb</u></i>"), 100);
    // The room between words is where it is written first, and there is only one.
    let shown = page("", "<b>a </b> <i> b</i>");
    let all = words(&shown.layout);
    assert!(all.contains("a b") && !all.contains("a  b"), "{all:?}");
    // The name of a box takes the room of its upper line.
    let css = "fieldset { margin: 0; padding: 0; border: 2px solid } legend, p { height: 10px; margin: 0 }";
    assert_eq!(
        high(css, "<fieldset><legend></legend><p></p></fieldset>"),
        22
    );
}

#[test]
fn icons_that_only_a_font_of_the_page_has_are_written() {
    let css = "i::before { content: '\\f59c' }";
    let shown = page(css, "<i></i>");
    let found = shown.layout.paints.iter().any(|p| match p {
        Paint::Text { text, .. } => text.contains('\u{f59c}'),
        _ => false,
    });
    assert!(found);
}

#[test]
fn numbers_are_reckoned_and_colours_made_from_others() {
    let p = "<p>x</p>";
    let is = |css: &str, want: &str| {
        assert_eq!(color(&format!("p {{ color: {css} }}"), p), want, "{css}");
    };
    is("rgb(calc(255 / 5) 0 max(10, 20))", "#330014");
    is("light-dark(#123456, red)", "#123456");
    is("hwb(120 0% 50%)", "#008000");
    is("rgb(from #102030 b g r)", "#302010");
    is("hsl(from #ff0000 h s calc(l / 2))", "#800000");
    is("color-mix(in srgb, #000, #fff 25%)", "#404040");
    // By the numbers of Chromium.
    is("color-mix(in oklab, red, blue)", "#8c53a2");
    is("oklch(from #3366cc calc(l + 0.1) c h)", "#5085ee");
    is("lab(from #3366cc l a b)", "#3366cc");
    let wide = |value: &str| {
        let css = format!("div {{ height: 10px; background: #0000fe; width: {value} }}");
        one(&page(&css, "<div></div>"), BLUE).2
    };
    assert_eq!(wide("round(up, 33px, 10px)"), 40);
    assert_eq!(wide("calc(100px * sin(30deg))"), 50);
    assert_eq!(wide("calc(1px * sqrt(400) + mod(7px, 5px))"), 22);
    assert_eq!(wide("calc(10px * (90px / 30px))"), 30);
    assert_eq!(wide("calc(1px * pow(2, 5))"), 32);
    assert_eq!(wide("hypot(30px, 40px)"), 50);
    assert_eq!(wide("abs(-12px)"), 12);
}

#[test]
fn names_may_be_registered() {
    let css = "@property --a { syntax: '<color>'; inherits: false; initial-value: #111 }\
               @property --b { syntax: '*'; inherits: true; initial-value: #222 }\
               div { --a: #333; --b: #444 }";
    let inside = "<div><p>x</p></div>";
    assert_eq!(
        color(&format!("{css} p {{ color: var(--a) }}"), inside),
        "#111111"
    );
    assert_eq!(
        color(&format!("{css} p {{ color: var(--b) }}"), inside),
        "#444444"
    );
    assert_eq!(
        color(&format!("{css} p {{ color: var(--b) }}"), "<p>x</p>"),
        "#222222"
    );
    let again = format!("{css} p {{ --b: initial; color: var(--b) }}");
    assert_eq!(color(&again, inside), "#222222");
}

#[test]
fn selectors_ask_what_stands_beside_and_what_fields_are() {
    let green = |selector: &str, html: &str| {
        let css = format!("p {{ color: #111 }} {selector} {{ color: #080 }}");
        color(&css, html) == "#008800"
    };
    // `:has()` minds how what it asks for stands to the element.
    let nested = "<p><b><i>x</i></b></p>";
    assert!(green("p:has(> b)", nested) && green("p:has(i)", nested));
    assert!(!green("p:has(> i)", nested) && green("p:has(> b > i)", nested));
    let beside = "<p>x</p><h1></h1><h2><i></i></h2>";
    assert!(green("p:has(+ h1)", beside) && !green("p:has(+ h2)", beside));
    assert!(green("p:has(~ h2)", beside) && green("p:has(~ h2 i)", beside));
    assert!(!green("p:has(h1)", beside));
    let many = "<div><b class=a></b><b></b><p class=a>x</p></div>";
    assert!(green("p:nth-child(2 of .a)", many) && !green("p:nth-child(3 of .a)", many));
    assert!(green("p:nth-last-child(1 of .a)", many));
    // What a field is and what is in it.
    let after = |field: &str| format!("{field}<p>x</p>");
    assert!(green("input:required + p", &after("<input required>")));
    assert!(green("input:optional + p", &after("<input>")));
    assert!(green("input:invalid + p", &after("<input required>")));
    assert!(green(
        "input:valid + p",
        &after("<input type=checkbox required checked>")
    ));
    assert!(green("input:read-only + p", &after("<input readonly>")));
    assert!(green("input:enabled + p", &after("<input>")));
    let off = "<fieldset disabled><input><p>x</p></fieldset>";
    assert!(!green("input:enabled + p", off));
    assert!(green(
        "form:invalid p",
        "<form><input required><p>x</p></form>"
    ));
    assert!(green("p:lang(nb)", "<div lang=nb-NO><p>x</p></div>"));
    assert!(!green("p:lang(en)", "<div lang=nb-NO><p>x</p></div>"));
    assert!(green("p:dir(rtl)", "<div dir=rtl><p>x</p></div>"));
    assert!(green("details:open", "<details open><p>x</p></details>"));
}

#[test]
fn a_page_fits_the_window_it_is_in() {
    let css = "p { background: #0000fe } @media (max-width: 600px) { p { background: #fe0000 } }\
               @media print { p { background: #00fe00 } }\
               @media (width >= 1200px) and (min-height: 100px) { p { background: #00fe00 } }";
    assert_eq!(boxes(&sized(css, "<p>x</p>", 800), BLUE).len(), 1);
    assert_eq!(boxes(&sized(css, "<p>x</p>", 500), RED).len(), 1);
    assert_eq!(boxes(&sized(css, "<p>x</p>", 1200), GREEN).len(), 1);
    let not = "@media not all and (min-width: 600px) { p { background: #fe0000 } }";
    assert_eq!(boxes(&sized(not, "<p>x</p>", 800), RED).len(), 0);
    assert_eq!(boxes(&sized(not, "<p>x</p>", 500), RED).len(), 1);
}

#[test]
fn boxes_have_the_size_they_say_and_margins_that_meet_are_one() {
    let css = "div { width: 200px; padding: 10px; border: 2px solid #000; background: #fe0000 }\
               .b { box-sizing: border-box; background: #0000fe }";
    let shown = page(css, "<div>a</div><div class=b>b</div>");
    let (red, blue) = (one(&shown, RED), one(&shown, BLUE));
    assert_eq!((red.0, red.1, red.2), (0, 0, 224));
    assert_eq!((blue.1, blue.2), (red.3, 200));
    // The larger of the two between them, and the first child's goes out over the top.
    let css = ".a { height: 10px; margin: 20px 0 30px; background: #fe0000 }\
               .b { height: 10px; margin-top: 12px; background: #0000fe }";
    let shown = page(
        css,
        "<section><div class=a></div></section><div class=b></div>",
    );
    assert_eq!(one(&shown, RED).1, 20);
    assert_eq!(one(&shown, BLUE).1, 60);
    // In the middle, and no wider than it may be.
    let css = "div { max-width: 300px; margin: 0 auto; height: 5px; background: #fe0000 }";
    assert_eq!(one(&page(css, "<div></div>"), RED), (250, 0, 300, 5));
    let css = "div { width: 50%; aspect-ratio: 2 / 1; background: #fe0000 }";
    assert_eq!(one(&page(css, "<div></div>"), RED), (0, 0, 400, 200));
}

#[test]
fn rows_share_out_the_room() {
    let row = "main { display: flex; width: 600px; gap: 10px } main > * { height: 20px }\
               .a { background: #fe0000 } .b { background: #0000fe } .c { background: #00fe00 }";
    let body = "<main><div class=a></div><div class=b></div><div class=c></div></main>";
    let with = |css: &str| page(&format!("{row} {css}"), body);
    let shown = with(".a, .c { flex: 1 } .b { flex: 2 }");
    assert_eq!(one(&shown, RED), (0, 0, 145, 20));
    assert_eq!(one(&shown, BLUE), (155, 0, 290, 20));
    assert_eq!(one(&shown, GREEN), (455, 0, 145, 20));
    // One that can be no larger leaves the rest to the others.
    let shown = with("main > * { flex: 1 } .a { max-width: 80px }");
    assert_eq!((one(&shown, RED).2, one(&shown, BLUE).2), (80, 250));
    // Too wide: each gives way by its size, but not one that will not.
    let shown = with("main > * { width: 300px } .a { flex-shrink: 0 }");
    assert_eq!((one(&shown, RED).2, one(&shown, BLUE).2), (300, 140));
    // Never narrower than its longest word.
    let body = "<main><div class=a><i>Sammenhengende</i></div><div class=b></div></main>";
    let shown = page(&format!("{row} .b {{ width: 5000px }}"), body);
    assert!(one(&shown, RED).2 > 90, "{:?}", one(&shown, RED));
    let shown = with("main { justify-content: space-between } main > * { width: 100px }");
    assert_eq!((one(&shown, BLUE).0, one(&shown, GREEN).0), (250, 500));
    let shown = with("main > * { width: 100px } .b { margin-left: auto }");
    assert_eq!((one(&shown, BLUE).0, one(&shown, GREEN).0), (390, 500));
    let shown = with("main { flex-direction: row-reverse } main > * { width: 100px }");
    assert_eq!((one(&shown, RED).0, one(&shown, GREEN).0), (500, 280));
    // Several lines, and an order of its own.
    let shown = with("main { flex-wrap: wrap } main > * { width: 250px } .c { order: -1 }");
    assert_eq!(one(&shown, GREEN), (0, 0, 250, 20));
    assert_eq!((one(&shown, BLUE).0, one(&shown, BLUE).1), (0, 30));
}

#[test]
fn what_stands_in_a_row_is_as_high_or_in_the_middle() {
    let css = "main { display: flex } .a { height: 100px; width: 10px }\
               .b { background: #fe0000; width: 50px }";
    let body = "<main><div class=a></div><div class=b></div></main>";
    assert_eq!(one(&page(css, body), RED), (10, 0, 50, 100));
    let middle = format!("{css} .b {{ height: 20px; align-self: center }}");
    assert_eq!(one(&page(&middle, body), RED), (10, 40, 50, 20));
    // A whole window with one thing in its middle.
    let css = "main { display: flex; min-height: 100vh; align-items: center; justify-content: center }\
               p { margin: 0; width: 100px; height: 40px; background: #fe0000 }";
    assert_eq!(
        one(&page(css, "<main><p></p></main>"), RED),
        (350, 280, 100, 40)
    );
    // Under each other, one of them taking what is left.
    let css = "main { display: flex; flex-direction: column; height: 200px; gap: 10px }\
               .a { height: 30px } .b { flex: 1; background: #fe0000 }";
    assert_eq!(one(&page(css, body), RED), (0, 40, 800, 160));
    // The last link of a card stands at its bottom, however little there is over it.
    let css = "main { display: flex; width: 400px } article { flex: 1; display: flex; flex-direction: column }\
               .high { height: 100px } a { margin-top: auto; height: 20px; background: #fe0000 }";
    let body =
        "<main><article><div class=high></div><a></a></article><article><a></a></article></main>";
    let all = boxes(&page(css, body), RED);
    assert_eq!(all, [(0, 100, 200, 20), (200, 100, 200, 20)]);
}

#[test]
fn grids_have_tracks_areas_and_as_many_columns_as_fit() {
    let kids = "<i class=a></i><i class=b></i><i class=c></i>";
    let css = "main { display: grid; gap: 10px } i { height: 20px }\
               .a { background: #fe0000 } .b { background: #0000fe } .c { background: #00fe00 }";
    let with = |own: &str| page(&format!("{css} {own}"), &format!("<main>{kids}</main>"));
    let shown = with("main { grid-template-columns: 100px 1fr 2fr }");
    assert_eq!(one(&shown, RED).2, 100);
    assert_eq!(one(&shown, BLUE), (110, 0, 227, 20));
    assert_eq!((one(&shown, GREEN).0, one(&shown, GREEN).2), (347, 453));
    let shown = with("main { grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)) }");
    assert_eq!(one(&shown, BLUE), (405, 0, 395, 20));
    assert_eq!(one(&shown, GREEN), (0, 30, 395, 20));
    // Fewer things than there is room for: they fill it, or leave it.
    let shown = with("main { grid-template-columns: repeat(auto-fit, minmax(100px, 1fr)) }");
    assert_eq!(one(&shown, RED).2, 260);
    let shown = with("main { grid-template-columns: repeat(auto-fill, minmax(100px, 1fr)) }");
    assert_eq!(one(&shown, RED).2, 106);
    let areas = "main { grid-template-areas: 'x x' 'y z'; grid-template-columns: 200px auto }\
                 .a { grid-area: x } .b { grid-area: z } .c { grid-area: y }";
    let shown = with(areas);
    assert_eq!(one(&shown, RED), (0, 0, 800, 20));
    assert_eq!(one(&shown, BLUE), (210, 30, 590, 20));
    assert_eq!(one(&shown, GREEN), (0, 30, 200, 20));
    let shown = with(
        "main { grid-template-columns: repeat(4, 1fr) } .a { grid-column: 1 / -1 } .b { grid-column: span 2 }",
    );
    assert_eq!((one(&shown, RED).2, one(&shown, BLUE).2), (800, 395));
    assert_eq!((one(&shown, GREEN).0, one(&shown, GREEN).1), (405, 30));
}

#[test]
fn what_is_placed_by_numbers_is_there_and_over_the_rest() {
    let css = "main { position: relative; height: 200px; width: 400px; margin: 50px }\
               .a { position: absolute; right: 10px; bottom: 20px; width: 30px; height: 40px; background: #fe0000 }\
               .b { position: absolute; inset: 0; background: #0000fe; z-index: 2 }\
               .c { position: absolute; top: 50%; left: 50%; width: 100px; height: 20px; transform: translate(-50%, -50%); background: #00fe00 }";
    let body = "<main><div class=b></div><div class=a></div><p><b class=c></b></p></main>";
    let shown = page(css, body);
    assert_eq!(one(&shown, RED), (410, 190, 30, 40));
    assert_eq!(one(&shown, BLUE), (50, 50, 400, 200));
    assert_eq!(one(&shown, GREEN), (200, 140, 100, 20));
    let order: Vec<u8> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Box { fill, .. } => Some(fill.0.b),
            _ => None,
        })
        .collect();
    assert_eq!(
        order.last(),
        Some(&0xfe),
        "the one in the highest layer is last"
    );
    let css = "div { position: relative; top: 5px; left: 7px; height: 10px; background: #fe0000 }";
    assert_eq!(one(&page(css, "<div></div>"), RED), (7, 5, 800, 10));
}

#[test]
fn words_go_round_what_floats_and_are_broken_at_the_edge() {
    let css = ".f { float: left; width: 100px; height: 40px; background: #fe0000 } p { margin: 0 }";
    let text = "ord ".repeat(300);
    let shown = page(css, &format!("<div class=f></div><p>{text}</p>"));
    let lines: Vec<(i32, i32, i32)> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Text {
                x, baseline, width, ..
            } => Some((*x, *baseline, *width)),
            _ => None,
        })
        .collect();
    assert!(lines.len() > 5);
    assert!(lines[0].0 == 100 && lines[1].0 == 100, "{lines:?}");
    assert!(
        lines[3].0 == 0,
        "under it they begin at the edge: {lines:?}"
    );
    assert!(lines.iter().all(|l| l.0 + l.2 <= 800), "{lines:?}");
    // What floats never sticks out of a box that is closed.
    let css = "main { overflow: hidden; background: #0000fe } .f { float: right; width: 10px; height: 70px }";
    assert_eq!(
        one(&page(css, "<main><div class=f></div></main>"), BLUE).3,
        70
    );
    let clear = "p { clear: both; margin: 0; background: #0000fe } .f { float: left; height: 70px; width: 9px }";
    assert_eq!(one(&page(clear, "<div class=f></div><p>x</p>"), BLUE).1, 70);
}

#[test]
fn no_word_is_lost_or_split_from_its_neighbour() {
    let body = "<p>ett<b>to</b> <i>tre</i>, fire</p><p>fem\n  seks</p>";
    assert_eq!(words(&page("", body).layout), "ettto tre, firefem seks");
    // `foo<b>bar</b>` is one word: it goes to the next line together.
    let css = "p { width: 90px; margin: 0 }";
    let shown = page(css, "<p>aaaa bbbb<b>cccc</b></p>");
    assert_eq!(at(&shown, "bbbb").1, at(&shown, "cccc").1);
    assert!(at(&shown, "bbbb").1 > at(&shown, "aaaa").1);
    let shown = page(
        "p { white-space: nowrap; width: 50px }",
        "<p>en lang linje uten brudd</p>",
    );
    assert_eq!(at(&shown, "en lang linje uten brudd").0, 0);
    let shown = page("p { width: 100px }", &format!("<p>{}</p>", "x".repeat(400)));
    assert_eq!(words(&shown.layout).len(), 400);
    let shown = page("", "<pre>a  b\n  c</pre>");
    assert_eq!(at(&shown, "a  b").0, 0);
    assert!(words(&shown.layout).contains("  c"));
    let shown = page("p { text-transform: uppercase }", "<p>blåbær</p>");
    assert_eq!(words(&shown.layout), "BLÅBÆR");
}

#[test]
fn tables_have_columns_and_cells_that_cover_several() {
    let css = "table { border-spacing: 0 } td { padding: 0; height: 20px; line-height: 20px }\
               .a { background: #fe0000 } .b { background: #0000fe } .c { background: #00fe00 }";
    let body = "<table style='width:400px'><tr><td class=a style='width:100px'><td class=b>\
                <tr><td colspan=2 class=c></table>";
    let shown = page(css, body);
    assert_eq!(one(&shown, GREEN), (0, 20, 400, 20));
    let (red, blue) = (one(&shown, RED), one(&shown, BLUE));
    assert_eq!((red.0, red.2 + blue.2, blue.0), (0, 400, red.2));
    let body = "<table><tr><td rowspan=2 class=a>x<td class=b>y<tr><td class=c>z</table>";
    let shown = page(css, body);
    assert_eq!(one(&shown, RED).3, 40);
    assert_eq!(one(&shown, GREEN).0, one(&shown, BLUE).0);
}

#[test]
fn links_are_where_their_words_are_and_as_large_as_their_box() {
    let body =
        "<p>les <a href=/a>hele saken</a></p><a href=/b class=k><h3>Kort</h3><p>med tekst</p></a>";
    let shown = page(".k { display: block; width: 300px }", body);
    let links: Vec<(&str, PxRect)> = shown
        .layout
        .interactive
        .iter()
        .filter_map(|i| match &i.action {
            Action::Link { href } => Some((href.as_str(), i.rect)),
            _ => None,
        })
        .collect();
    assert_eq!(links.iter().map(|l| l.0).collect::<Vec<_>>(), ["/a", "/b"]);
    let words_at = at(&shown, "hele saken");
    assert!(links[0].1.contains(words_at.0 + 2, words_at.1 - 2));
    assert_eq!(links[1].1.w, 300);
    assert!(links[1].1.h > 50);
}

#[test]
fn what_is_only_to_be_read_aloud_is_not_seen() {
    let hidden = ".h { position: absolute; width: 1px; height: 1px; overflow: hidden }";
    let body = "<span class=h>Hopp til innhold</span><p>synlig</p>";
    assert_eq!(words(&page(hidden, body).layout), "synlig");
    let off = ".h { position: absolute; left: -9999px }";
    assert_eq!(words(&page(off, body).layout), "synlig");
    assert_eq!(
        words(&page(".h { visibility: hidden }", body).layout),
        "synlig"
    );
    assert_eq!(words(&page(".h { display: none }", body).layout), "synlig");
    // Words that wait for a script to show them are shown: none ever comes.
    assert!(words(&page(".h { opacity: 0 }", body).layout).contains("Hopp"));
}

#[test]
fn things_are_drawn_before_and_after_as_the_page_says() {
    let css = "p::before { content: '→ ' } p::after { content: '\\00a0\\2713'; color: #fe0000 }\
               p:empty::before { content: none } .t::before { content: ''; display: block; height: 8px; background: #fe0000 }";
    let shown = page(css, "<p>ord</p><div class=t></div>");
    assert_eq!(words(&shown.layout), "→ ord ✓");
    // A star that no font has is a dot.
    assert_eq!(words(&page("", "<p>en ✦ to ♥</p>").layout), "en • to ♥");
    assert_eq!(one(&shown, RED).3, 8);
}

#[test]
fn the_paper_is_that_of_the_page_and_colours_mix_with_what_is_behind() {
    let shown = page(
        "body { background: #111 } p { color: rgba(255,255,255,.5) }",
        "<p>x</p>",
    );
    let paper = shown.behind.expect("a colour");
    assert_eq!((paper.r, paper.g, paper.b), (0x11, 0x11, 0x11));
    let ink = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Text { color, .. } => Some(color.r),
        _ => None,
    });
    assert_eq!(ink, Some(0x88));
}

/// A fifth of the stack an app has (`APP_STACK` in `kernel/build.rs`), for what is above.
const STACK: usize = 800 * 1024;

#[test]
fn deep_wide_and_hostile_pages_come_to_an_end() {
    let work = || {
        let deep = |open: &str, close: &str, n: usize| {
            format!("{}SLUTT{}", open.repeat(n), close.repeat(n))
        };
        let flex = "div { display: flex; flex: 1; min-height: 10% } section { display: grid; height: 100% }";
        for (css, body) in [
            ("", deep("<div>", "</div>", 98)),
            (flex, deep("<div>", "</div>", 98)),
            (flex, deep("<section>", "</section>", 98)),
            ("b { display: inline-block }", deep("<b>", "</b>", 98)),
            ("", deep("<table><tr><td>", "</table>", 30)),
            ("", deep("<ul><li>", "</ul>", 45)),
            (
                "i { position: absolute; inset: 0 }",
                deep("<i>", "</i>", 98),
            ),
            ("i { float: left; width: 60% }", deep("<i>", "</i>", 98)),
            (
                "p { display: flex; flex-wrap: wrap }",
                "<p>a</p>".repeat(4000),
            ),
            ("p { float: left; width: 33% }", "<p>a</p>".repeat(3000)),
            (
                "* { width: 9999999px; margin: -99999px; padding: 99999999px }",
                "<p>x</p>".into(),
            ),
            (
                "* { font-size: 1000em; line-height: 99999 }",
                "<p><b>x</b></p>".into(),
            ),
            (
                "main { display: grid; grid-template-columns: repeat(9999, 1px) }",
                "<main><p>x</main>".into(),
            ),
            (
                "p { grid-column: 9999999 / -99999 } main { display: grid }",
                "<main><p>x</main>".into(),
            ),
            (
                "a b c d e f g h * * * * * * * * * * i { color: red }",
                deep("<i>", "</i>", 98),
            ),
        ] {
            let start = Instant::now();
            let shown = page(css, &body);
            let took = start.elapsed();
            assert!(took.as_millis() < 4000, "{css}: {took:?}");
            assert!(shown.layout.height > 0);
        }
        assert!(words(&page("", &deep("<div>", "</div>", 98)).layout).contains("SLUTT"));
        assert!(words(&page(flex, &deep("<div>", "</div>", 98)).layout).contains("SLUTT"));
    };
    // Unoptimised code takes several times the room on the stack.
    let stack = if cfg!(debug_assertions) {
        8 * STACK
    } else {
        STACK
    };
    let thread = std::thread::Builder::new().stack_size(stack).spawn(work);
    thread.expect("a thread").join().expect("the pages");
}

#[test]
fn nothing_in_a_sheet_or_a_page_stops_the_reading() {
    let mut state = 0x2545_f491u32;
    let mut next = |n: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize % n
    };
    let pieces = [
        "p",
        ".a",
        "#b",
        "{",
        "}",
        ";",
        ":",
        "(",
        ")",
        "\"",
        "'",
        "\\",
        ",",
        " ",
        "@media",
        "@layer",
        "calc(",
        "var(--x",
        "var(--x)",
        "--x:",
        "min(",
        "1px",
        "50%",
        "-3em",
        "1e9px",
        "999999999999",
        "display:",
        "flex",
        "grid",
        "table",
        "inline-block",
        "none",
        "position:",
        "absolute",
        "fixed",
        "float:left",
        "width:",
        "height:",
        "margin:",
        "padding:",
        "auto",
        "border:",
        "solid",
        "#fff",
        "rgb(",
        "/",
        "*",
        "/*",
        "*/",
        "!important",
        "grid-template-columns:",
        "repeat(",
        "auto-fill",
        "1fr",
        "minmax(",
        "[",
        "]",
        "=",
        "~",
        "|",
        "^",
        "$",
        "+",
        ">",
        "::before",
        ":not(",
        ":nth-child(",
        "2n+1",
        "content:",
        "å",
        "€",
        "\n",
        "transform:",
        "translate(",
        "font:",
        "span 3",
        "-1",
        "grid-area:",
        "&",
        "letter-spacing:",
        "z-index:",
        "order:",
        "oklch(",
        "linear-gradient(",
    ];
    let bodies = [
        "<div class=a id=b><p>ord <b>flere</b> ord</p><p class=a>x</p></div>",
        "<ul class=a><li>1<li id=b>2</ul><table><tr><td class=a>c<td><p>d</table>",
        "<p class=a>a<span id=b>b<div>c</div>d</span></p>",
    ];
    for _ in 0..6000 {
        let mut css = String::new();
        for _ in 0..next(40) {
            css.push_str(pieces[next(pieces.len())]);
            if next(3) == 0 {
                css.push(' ');
            }
        }
        // Some of it where it is sure to be read.
        let css = if next(2) == 0 {
            format!("p, .a, #b {{ {css} }}")
        } else {
            css
        };
        let shown = sized(&css, bodies[next(3)], 120 + next(900) as i32);
        assert!(shown.layout.height >= 1, "{css}");
    }
    assert_eq!(split_top("a, b(c, d), 'e,f'", ',').len(), 3);
}

#[test]
fn what_every_page_starts_from_can_be_read() {
    let mut sheets = Sheets::default();
    sheets.add(PLAIN);
    // It is not looked through each time it is read, so it is here.
    let blocks = PLAIN.split('{').skip(1).filter_map(|b| b.split_once('}'));
    let mut seen = 0;
    for (block, _) in blocks {
        for (name, value) in super::sheet::declarations_raw(block) {
            assert!(super::grammar::is_valid(&name, &value), "{name}: {value}");
            seen += 1;
        }
    }
    assert!(seen > 100);
    let shown = page(
        "",
        "<h1>Stor</h1><p>liten</p><ol start=3><li>tre<li value=9>ni<li>ti</ol>",
    );
    let all = words(&shown.layout);
    assert!(
        all.contains("3.") && all.contains("9.") && all.contains("10."),
        "{all}"
    );
    assert!(at(&shown, "Stor").1 < at(&shown, "liten").1);
    let all = super::sheet::imports(
        "@charset 'x'; @import url('a.css') screen; @layer u; @import \"b.css\" layer(x) supports(top: 0);\
         p { color: red } @import 'late.css';",
    );
    let all: Vec<(&str, &str)> = all.iter().map(|i| (&i.address[..], &i.when[..])).collect();
    let want = [("a.css", "screen"), ("b.css", "layer(x) supports(top: 0)")];
    assert_eq!(all, want);
}

#[test]
fn what_floats_is_over_the_grounds_beside_it_and_under_no_words() {
    let css = "p { margin: 0 } .a { float: right; width: 100px; height: 50px; background: #fe0000 }\
               .b { background: #0000fe; height: 30px } .c { display: flow-root; background: #00fe00; height: 9px }";
    let shown = page(
        css,
        "<div class=a>i</div><div class=b>ved siden</div><div class=c></div>",
    );
    let at = |hex| {
        let want = ink(hex, Ink::BLACK).expect("a colour");
        let want = Color::rgb(want.r, want.g, want.b);
        let is = |p: &Paint| matches!(p, Paint::Box { fill, .. } if fill.0 == want);
        shown.layout.paints.iter().position(is).expect("a box")
    };
    let words = |said: &str| {
        let is = |p: &Paint| matches!(p, Paint::Text { text, .. } if text == said);
        shown.layout.paints.iter().position(is).expect("words")
    };
    assert!(at(BLUE) < at(RED) && at(RED) < words("i") && at(RED) < words("ved siden"));
    // A box that keeps its floats to itself stands beside the others.
    assert_eq!((one(&shown, BLUE).2, one(&shown, GREEN).2), (800, 700));
}

#[test]
fn shadows_are_round_their_box_and_pictures_cut_out_of_a_colour_are_left_out() {
    let css = "div { width: 100px; height: 40px; background: #fe0000; border-radius: 8px;\
               box-shadow: 4px 6px #0000fe, 0 0 10px 2px rgba(0, 0, 0, .5), inset 0 0 3px red }\
               i { display: block; height: 9px; background: #00fe00; mask-image: url(ikon.svg) }";
    let shown = page(css, "<div></div><i></i>");
    let shades: Vec<_> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Shade {
                rect,
                round,
                blur,
                ink,
                inside: false,
                ..
            } => Some((*rect, *round, *blur, *ink)),
            _ => None,
        })
        .collect();
    assert_eq!(shades.len(), 2);
    assert_eq!(
        (shades[0].0, shades[0].1, shades[0].2),
        (PxRect::new(-2, -2, 104, 44), Round::of([10; 4]), 10)
    );
    assert_eq!((shades[1].0, shades[1].2), (PxRect::new(4, 6, 100, 40), 0));
    assert!(boxes(&shown, GREEN).is_empty());
}

#[test]
fn what_is_over_in_a_box_is_scrolled_to_in_it() {
    let css = "div { max-height: 50px } .s { overflow: auto } .c { overflow: hidden }\
               p { height: 90px; margin: 0; background: #fe0000 } p + p { background: #00fe00 }";
    let shown = page(css, "<div class=s><p></p><p><a href=x>a</a></p></div>");
    let mut layout = shown.layout.clone();
    assert_eq!(layout.height, 50, "the page is no higher for it");
    let area = &layout.areas[0];
    assert_eq!(
        (area.rect, area.most),
        (PxRect::new(0, 0, 800, 50), (0, 130))
    );
    // Out of sight it cannot be pressed.
    let link = |l: &crate::layout::Layout| l.interactive[0].rect;
    assert_eq!(link(&layout).h, 0);
    let (red, green, white) = ((0xfe, 0, 0), (0, 0xfe, 0), (255, 255, 255));
    assert_eq!(painted(&shown)(400, 49), red);
    // The wheel over it, and not beside it.
    assert_eq!(layout.wheel((400, 60), 60), None);
    assert_eq!(layout.wheel((400, 20), 60), Some(0));
    let now = |layout: &crate::layout::Layout| {
        painted(&Shown {
            layout: layout.clone(),
            behind: None,
        })
    };
    assert_eq!([29, 30].map(|y| now(&layout)(400, y)), [red, green]);
    let r = link(&layout);
    assert!((28..32).contains(&r.y) && r.h > 5, "{r:?}");
    // It ends where there is no more, and then what is around it has the wheel.
    assert_eq!(layout.wheel((400, 20), 500), Some(0));
    assert_eq!(layout.areas[0].gone, (0, 130));
    assert_eq!(layout.wheel((400, 20), 10), None);
    assert_eq!(now(&layout)(400, 0), green);
    // A bar tells how far it is, and none does where all is seen or none is wanted.
    assert_ne!(now(&layout)(795, 40), green);
    assert_eq!(now(&layout)(795, 5), green);
    let bare = std::format!("{css} .s {{ scrollbar-width: none }}");
    let shown = page(&bare, "<div class=s><p></p><p></p></div>");
    assert_eq!(painted(&shown)(795, 5), red);
    let shown = page(css, "<div class=s></div>");
    assert!(shown.layout.areas.is_empty());
    // One that only cuts off is not scrolled by hand.
    let shown = page(css, "<div class=c><p></p><p></p></div>");
    assert!(shown.layout.areas.is_empty());
    assert_eq!(shown.layout.height, 50);
    assert_ne!(white, painted(&shown)(400, 49));
}

#[test]
fn boxes_are_scrolled_across_inside_each_other_and_with_what_stays() {
    // Code that is wider than its box, in a part of the page that goes down.
    let css = "main { height: 200px; overflow-y: auto } pre { width: 100px; margin: 0; overflow-x: auto }\
               pre div { width: 300px; height: 40px; background: #fe0000 }\
               h2 { margin: 0; height: 20px; position: sticky; top: 0; background: #0000fe }\
               p { height: 500px; margin: 0 }";
    let body = "<main><h2 id=h></h2><p></p><pre><div><a id=in href=x style='margin-left:250px'>a</a></div></pre><p></p></main>";
    let mut layout = page(css, body).layout;
    let [main, pre] = [&layout.areas[0], &layout.areas[1]];
    assert_eq!((main.most, pre.most), ((0, 860), (200, 0)));
    assert_eq!(
        (pre.within, pre.rect),
        (Some(0), PxRect::new(0, 520, 100, 40))
    );
    // A `#` link to what is in both brings the outer one there, as far as it goes.
    let (y, moved) = layout.bring_anchor("in").expect("it is there");
    assert!(moved && (0..200).contains(&y), "{y}");
    // To press it, it is brought into sight both ways.
    assert!(layout.bring_press(0));
    let r = layout.interactive[0].rect;
    assert!(
        r.x >= 0 && r.x + r.w <= 100 && r.w > 3 && r.y >= 0 && r.y + r.h <= 200,
        "{r:?}"
    );
    assert_eq!(layout.areas[1].gone.1, 0);
    // What sticks stays at the top of the part, not of the page.
    layout.roll(0, (0, 300));
    assert!(layout.is_unstuck(0, 600));
    layout.stick(0, 600);
    assert!(!layout.is_unstuck(0, 600));
    let at = painted(&Shown {
        layout: layout.clone(),
        behind: None,
    });
    assert_eq!([at(400, 0), at(400, 19)], [(0, 0, 0xfe); 2]);
    assert_ne!(at(400, 21), (0, 0, 0xfe));
    assert_eq!(
        layout
            .places
            .iter()
            .filter(|p| p.1 == PxRect::new(0, 0, 800, 20))
            .count(),
        1
    );
    let over = layout.over(400, 10).expect("it lies over");
    assert_eq!(over.area, Some(0));
    assert!(layout.over(400, 30).is_none());
    // And back again it is as it was.
    layout.roll(0, (0, 0));
    layout.roll(1, (0, 0));
    layout.stick(0, 600);
    assert_eq!(layout, page(css, body).layout);
}

#[test]
fn what_is_placed_from_outside_a_scrolled_box_is_not_scrolled() {
    // What is placed by a box further out does not go along, and what is fixed neither;
    // what is behind the rest of it does.
    let css = "main { position: relative } .s { height: 100px; overflow: auto } p { height: 300px; margin: 0 }\
               b { position: absolute; top: 10px; left: 0; width: 10px; height: 10px; background: #fe0000 }\
               i { position: fixed; top: 30px; left: 0; width: 10px; height: 10px; background: #00fe00 }\
               .in { position: relative } u { position: absolute; z-index: -1; top: 50px; left: 0; width: 10px; height: 10px; background: #0000fe }";
    let body = "<main><div class=s><p></p><b></b><i></i><div class=in><u></u></div></div></main>";
    let mut layout = page(css, body).layout;
    let seen = |layout: &crate::layout::Layout, at: (i32, i32)| {
        painted(&Shown {
            layout: layout.clone(),
            behind: None,
        })(at.0, at.1)
    };
    let most = layout.areas[0].most.1;
    assert_eq!(most, 260);
    layout.roll(0, (0, most));
    assert_eq!(seen(&layout, (5, 15)), (0xfe, 0, 0));
    assert_eq!(seen(&layout, (5, 35)), (0, 0xfe, 0));
    assert_eq!(seen(&layout, (5, 95)), (0, 0, 0xfe));
    // How far it has gone is kept when the page is laid out anew.
    let doc = parse_page(&format!("<!doctype html><html><body>{body}</body></html>"));
    let mut sheets = Sheets::default();
    sheets.add(css);
    let dom = super::dom::Dom::new(&doc.root);
    let at = dom
        .nodes
        .iter()
        .position(|n| n.el.attr("class") == Some("s"));
    let mut fields = super::fields::Fields::default();
    fields.rolled.insert(at.expect("it is there"), (0, 9999));
    let (fonts, pictures) = (Rc::default(), Pictures::default());
    let shown = super::out::show_filled(&doc.root, &sheets, (&fonts, &pictures, &fields), 800, 600);
    assert_eq!(shown.layout.areas[0].gone, (0, most));
}

/// The page painted, a pixel at a time.
fn painted(shown: &Shown) -> impl Fn(i32, i32) -> (u8, u8, u8) + use<> {
    let (w, h) = (shown.layout.width, shown.layout.height);
    let mut px = std::vec![0u32; (w * h) as usize];
    let mut c = zelqa_gfx::Canvas::new(&mut px, w as u32, h as u32).expect("a canvas");
    let light = zelqa_design::Appearance::Light.palette();
    let white = Color::rgb(255, 255, 255);
    let clip = PxRect::new(0, 0, w, h);
    crate::render::paint_at(
        &mut c,
        &shown.layout,
        light,
        white,
        ((0, 0), 1),
        clip,
        |_| None,
    );
    move |x, y| {
        let [_, r, g, b] = px[(y * w + x) as usize].to_be_bytes();
        (r, g, b)
    }
}

#[test]
fn what_is_behind_all_else_is_over_the_ground_of_its_box() {
    let css = ".r { position: relative; z-index: 0; background: #00fe00; height: 40px }\
               .r i { position: absolute; z-index: -1; inset: 10px; background: #fe0000 }\
               .r p { margin: 0; width: 60px; height: 40px; background: #0000fe }";
    let shown = page(css, "<div class=r><p></p><i>TEKST</i></div>");
    assert!(words(&shown.layout).contains("TEKST"));
    let at = painted(&shown);
    assert_eq!(at(2, 2), (0, 0, 0xfe));
    assert_eq!(at(30, 20), (0, 0, 0xfe), "under the words' box");
    assert_eq!(at(400, 20), (0xfe, 0, 0), "over the ground");
    assert_eq!(at(400, 5), (0, 0xfe, 0));
    // A box that is no layer of its own has it behind its ground.
    let css = css.replace("; z-index: 0", "");
    assert_eq!(
        painted(&page(&css, "<div class=r><i></i></div>"))(400, 20),
        (0, 0xfe, 0)
    );
}

#[test]
fn many_heavy_selectors_come_to_an_end() {
    let mut css = String::from(".k { color: #fe0000 }");
    for n in 0..1500 {
        css += &format!("div div div div div>p~p:not(:has(div)), .a{n} div * {{ color: red }}");
    }
    css += "p.siste { color: #0000fe }";
    let deep = |s: &str| s.repeat(60);
    let body = format!(
        "{}{}<p class=siste>slutt</p>{}",
        deep("<div>"),
        "<p>x</p>".repeat(1000),
        deep("</div>")
    );
    let start = Instant::now();
    let shown = page(&css, &body);
    let limit = if cfg!(debug_assertions) { 40 } else { 4 };
    assert!(start.elapsed().as_secs() < limit, "{:?}", start.elapsed());
    // What speaks of the element alone still counts.
    let last = shown.layout.paints.iter().rev().find_map(|p| match p {
        Paint::Text { text, color, .. } if text == "slutt" => Some(*color),
        _ => None,
    });
    assert!(last.is_some());
}

#[test]
fn what_the_page_draws_says_what_it_names_and_counts() {
    let said = |css: &str, body: &str| words(&page(css, body).layout);
    let css = "a::after { content: \" (\" attr(href)\")\" }";
    assert_eq!(said(css, "<a href=x>y</a>"), "y (x)");
    let css = "a:not(:last-child)::after { content: \" / \" / \"skille\" }";
    assert_eq!(said(css, "<a>A</a><a>B</a><a>C</a>"), "A / B / C");
    let css = "body { counter-reset: k } h2 { counter-increment: k; counter-reset: u }\
               h2::before { content: counter(k, upper-roman) \". \" }\
               h3::before { counter-increment: u; content: counter(k) '.' counter(u) ' ' }";
    let body = "<h2>en</h2><h3>a</h3><h3>b</h3><h2>to</h2><h3>c</h3>";
    assert_eq!(said(css, body), "I. en1.1 a1.2 bII. to2.1 c");
    let css = "ol { counter-reset: p; list-style: none } li { counter-increment: p }\
               li::before { content: counters(p, '.') ' ' }";
    let body = "<ol><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ol>";
    assert_eq!(said(css, body), "1 a1.1 b1.2 c2 d");
    let css = "ol { list-style: lower-alpha }";
    assert_eq!(said(css, "<ol start=26><li>x<li>y</ol>"), "z.xaa.y");
    let body = "<ol type=I><li>x<li>y</ol><ol type=a><li>z</ol>";
    assert_eq!(said("", body), "I.xII.ya.z");
}

#[test]
fn cells_with_no_row_are_beside_each_other() {
    let css =
        ".t { display: table; width: 100% } .t div { display: table-cell; background: #fe0000 }";
    let shown = page(css, "<div class=t><div>a</div> <div>b</div></div>");
    let all = boxes(&shown, RED);
    assert_eq!((all.len(), all[0].1), (2, all[1].1));
    assert!(
        all[1].0 >= all[0].0 + all[0].2 && all[0].2 + all[1].2 == 800,
        "{all:?}"
    );
}

#[test]
fn what_is_seen_through_is_so_once() {
    let css = "div { background: #000; color: #fff; opacity: .5 }";
    let ink = |shown: Shown| {
        let ink = shown.layout.paints.iter().find_map(|p| match p {
            Paint::Text { color, .. } => Some(color.r),
            _ => None,
        });
        ink.expect("words")
    };
    assert_eq!(
        ink(page(css, "<div>x</div>")),
        255,
        "white is white on a white page"
    );
    assert_eq!(
        ink(page(
            &format!("body {{ background: #000 }} {css}"),
            "<div>x</div>"
        )),
        128
    );
}

#[test]
fn long_words_end_in_dots() {
    let long = "Blåbærsyltetøy med rømme og vafler til alle som vil ha";
    let css = "p { width: 120px; margin: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }";
    let shown = page(css, &format!("<p>{long}</p>"));
    let all = words(&shown.layout);
    assert!(
        all.ends_with('…') && long.starts_with(all.trim_end_matches('…')),
        "{all}"
    );
    let end = shown.layout.paints.iter().filter_map(|p| match p {
        Paint::Text { x, width, .. } => Some(x + width),
        _ => None,
    });
    assert!(end.max().is_some_and(|x| x <= 120 && x > 90));
    let css = "p { width: 120px; margin: 0; line-height: 20px; display: -webkit-box;\
               -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden }";
    let shown = page(css, &format!("<p>{long}</p>"));
    assert_eq!(shown.layout.height, 40);
    assert!(words(&shown.layout).ends_with('…'));
    // Short enough: nothing is added.
    assert_eq!(words(&page(css, "<p>kort</p>").layout), "kort");
}

#[test]
fn old_prices_have_a_line_through_them() {
    let shown = page("s { color: #fe0000 }", "<p><s>200 kr</s> 100 kr</p>");
    let (x, base) = at(&shown, "200 kr");
    let line = one(&shown, RED);
    assert!(
        line.0 == x && line.1 < base && line.1 > base - 9 && line.3 == 1,
        "{line:?}"
    );
}

#[test]
fn a_blend_is_painted_with_all_its_colours() {
    let css = "div { height: 100px; width: 100px; background: linear-gradient(90deg, #f00, #ff0 50%, #0f0) }";
    let at = painted(&page(css, "<div></div>"));
    #[track_caller]
    fn near(a: (u8, u8, u8), b: (i32, i32, i32)) {
        let off = |a: u8, b: i32| (i32::from(a) - b).abs() < 9;
        assert!(
            off(a.0, b.0) && off(a.1, b.1) && off(a.2, b.2),
            "{a:?} {b:?}"
        );
    }
    near(at(0, 50), (255, 0, 0));
    near(at(50, 5), (255, 255, 0));
    near(at(99, 90), (0, 255, 0));
    // Dots from a small piece over and over, over a plain colour.
    let css = "div { height: 100px; width: 100px; background-color: #00f;\
               background-image: radial-gradient(circle, #f00 4px, transparent 4px); background-size: 20px 20px }";
    let at = painted(&page(css, "<div></div>"));
    for (x, y) in [(10, 10), (50, 70)] {
        near(at(x, y), (255, 0, 0));
        near(at(x + 9, y + 9), (0, 0, 255));
    }
    let css = "div { height: 40px; background: repeating-linear-gradient(90deg, #f00 0 10px, #00f 10px 20px) }";
    let at = painted(&page(css, "<div></div>"));
    for x in [0, 200, 640] {
        near(at(x + 4, 9), (255, 0, 0));
        near(at(x + 14, 9), (0, 0, 255));
    }
    // Words that show a blend are seen.
    let css = "p { background: linear-gradient(red, red); -webkit-background-clip: text; color: transparent }";
    let shown = page(css, "<p>synlig</p>");
    assert_eq!(words(&shown.layout), "synlig");
}

#[test]
fn round_corners_cut_off_what_is_inside() {
    let css = "div { width: 100px; height: 100px; border-radius: 30px; overflow: hidden }\
               p { margin: 0; height: 100px; background: #fe0000 }";
    let at = painted(&page(
        css,
        "<div><p></p></div><p style='height:9px;background:#0000fe'></p>",
    ));
    assert_eq!((at(1, 1), at(98, 98)), ((255, 255, 255), (255, 255, 255)));
    assert_eq!((at(50, 1), at(12, 12)), ((0xfe, 0, 0), (0xfe, 0, 0)));
    assert_eq!(at(1, 101), (0, 0, 0xfe), "what comes after is whole");
    let css =
        "div { width: 100px; height: 60px; border-radius: 20px; border-left: 6px solid #fe0000 }";
    let at = painted(&page(css, "<div></div>"));
    assert_eq!((at(0, 0), at(2, 30)), ((255, 255, 255), (0xfe, 0, 0)));
}

#[test]
fn a_grid_knows_its_lines_by_name_and_fills_its_holes() {
    let css = "main { display: grid; width: 600px; grid-template-columns: [helt-start a] 100px [midt-start] 1fr [midt-end] 100px [helt-end] }\
               p { margin: 0; height: 10px; grid-column: midt } .r { grid-column: helt; background: #fe0000 }\
               .b { background: #0000fe } .g { grid-column: a / midt-end; background: #00fe00 }";
    let shown = page(
        css,
        "<main><p class=b></p><p class=r></p><p class=g></p></main>",
    );
    assert_eq!(one(&shown, BLUE), (100, 0, 400, 10));
    assert_eq!(one(&shown, RED), (0, 10, 600, 10));
    assert_eq!(one(&shown, GREEN), (0, 20, 500, 10));
    let css = "main { display: grid; width: 300px; grid-template-columns: repeat(3, 1fr); grid-auto-flow: dense }\
               i { height: 10px } .w { grid-column: span 2 } .b { background: #0000fe }";
    let shown = page(
        css,
        "<main><i class=w></i><i class=w></i><i class=b></i></main>",
    );
    assert_eq!(one(&shown, BLUE), (200, 0, 100, 10));
}

#[test]
fn lines_of_two_colours_meet_in_a_slant() {
    let css = "i { display: block; width: 0; border: 10px solid transparent; border-top-color: #fe0000; border-bottom: 0 }";
    let at = painted(&page(css, "<i></i>"));
    let (red, white) = ((0xfe, 0, 0), (255, 255, 255));
    assert_eq!(
        (at(10, 1), at(10, 7), at(2, 7), at(18, 7)),
        (red, red, white, white)
    );
}

#[test]
fn the_older_ways_of_tables_and_letters_still_count() {
    let shown = page(
        "",
        "<table border=1><tr><td>a<td>b</table><font size=5>stor</font>",
    );
    // The table stands out, and its two cells are pressed into it.
    let lined = |how: Stroke| {
        let all = shown.layout.paints.iter();
        let all = all.filter(|p| {
            matches!(p, Paint::Box { border: [1, 1, 1, 1], lines, strokes, .. }
                if lines[0].0 == Color::rgb(0, 0, 0) && *strokes == [how; 4])
        });
        all.count()
    };
    assert_eq!((lined(Stroke::Outset), lined(Stroke::Inset)), (1, 2));
    let large = |p: &Paint| matches!(p, Paint::Text { text, px: 24, .. } if text == "stor");
    assert!(shown.layout.paints.iter().any(large));
    let css = "ul { list-style: inside; padding: 0 }";
    let shown = page(css, "<ul><li>en</ul>");
    // The dot is a shape among the words, as in other browsers.
    assert_eq!(words(&shown.layout), " en");
    let dot =
        |p: &Paint| matches!(p, Paint::Box { rect, fill, .. } if rect.w == rect.h && fill.1 == 255);
    assert!(shown.layout.paints.iter().any(dot));
}

#[test]
fn tables_are_no_narrower_than_their_words_and_no_lower_than_what_covers_them() {
    // Lines that are shared take no room from the words.
    let css = "table { border-collapse: collapse } td { border: 1px solid; padding: 4px 8px; line-height: 20px }";
    let shown = page(css, "<table><tr><td>Energi og mer<td>310 kcal</table>");
    assert_eq!(at(&shown, "Energi og mer").1, at(&shown, "310 kcal").1);
    assert!(shown.layout.height <= 32, "{}", shown.layout.height);
    // One that covers two rows makes them high enough, and one over two columns wide enough.
    let css = "td { padding: 0; line-height: 10px } table { border-spacing: 0 }\
               .a { height: 90px } .b { background: #fe0000 } .c { background: #0000fe }";
    let body = "<table><tr><td rowspan=2><div class=a></div><td class=b>x<tr><td class=c>y</table>";
    let shown = page(css, body);
    assert_eq!(one(&shown, RED).3 + one(&shown, BLUE).3, 90);
    let css = "table { border-spacing: 0 } td { padding: 0 } .w { width: 300px; height: 5px }\
               .b { background: #fe0000 } .c { background: #0000fe }";
    let body = "<table><tr><td colspan=2><div class=w></div><tr><td class=b>x<td class=c>y</table>";
    let shown = page(css, body);
    assert_eq!(one(&shown, RED).2 + one(&shown, BLUE).2, 300);
    // The room between rows is not that between columns.
    let css = "table { border-spacing: 20px 3px } td { padding: 0; width: 30px; height: 30px; background: #fe0000 }";
    let all = boxes(&page(css, "<table><tr><td><td><tr><td><td></table>"), RED);
    assert_eq!(
        (all[1].0 - all[0].0, all[2].1 - all[0].1, all[0].1),
        (50, 33, 3)
    );
    // What stands over the table is not on its ground.
    let css = "table { background: #fe0000 } caption { height: 40px } td { height: 20px }";
    let shown = page(css, "<table><caption>x</caption><tr><td>y</table>");
    assert_eq!(one(&shown, RED).1, 40);
}

#[test]
fn a_part_of_a_table_ends_the_row_before_it() {
    let body = "<table><tr><th>A<th>B<tbody><tr><td>1<td>2<tfoot><tr><td>3</table>";
    let shown = page("", body);
    let (a, b) = (at(&shown, "A"), at(&shown, "B"));
    assert!(at(&shown, "1").1 > a.1 && at(&shown, "3").1 > at(&shown, "2").1);
    assert!((at(&shown, "2").0 - b.0).abs() < 12 && a.1 == b.1);
}

#[test]
fn margins_stay_inside_what_stands_in_a_row_or_a_grid() {
    for how in ["flex", "grid"] {
        let css = format!(
            "main {{ display: {how} }} div {{ background: #fe0000 }} p {{ margin: 15px 0; height: 20px; width: 30px }}"
        );
        let shown = page(&css, "<main><div><p></p></div></main>");
        assert_eq!(one(&shown, RED).3, 50, "{how}");
    }
}

#[test]
fn what_floats_has_a_box_of_its_own() {
    let css =
        "div { float: left; background: #fe0000 } i { float: left; width: 20px; height: 70px }";
    assert_eq!(one(&page(css, "<div><i></i></div>"), RED), (0, 0, 20, 70));
}

#[test]
fn rows_have_the_sizes_that_stand_beside_their_areas() {
    let css = "main { display: grid; height: 200px; grid-template: 'a a' 56px [x] 'b c' 1fr / 200px 1fr }\
               .a { grid-area: a; background: #fe0000 } .b { grid-area: b; background: #0000fe }\
               .c { grid-area: c; background: #00fe00 }";
    let shown = page(
        css,
        "<main><i class=a></i><i class=b></i><i class=c></i></main>",
    );
    assert_eq!(one(&shown, RED), (0, 0, 800, 56));
    assert_eq!(one(&shown, BLUE), (0, 56, 200, 144));
    assert_eq!(one(&shown, GREEN).0, 200);
}

#[test]
fn each_corner_is_as_round_as_it_says() {
    let css =
        "div { height: 30px; width: 100px; background: #fe0000; border-radius: 20px 20px 0 0 }";
    let shown = page(css, "<div></div>");
    let at = painted(&shown);
    let (red, white) = ((0xfe, 0, 0), (255, 255, 255));
    assert_eq!(
        (at(1, 1), at(98, 1), at(0, 29), at(99, 29)),
        (white, white, red, red)
    );
    assert_eq!((at(0, 19), at(50, 0)), (red, red));
    let css =
        "div { height: 40px; width: 40px; background: #fe0000; border-bottom-right-radius: 50% }";
    let at = painted(&page(css, "<div></div>"));
    assert_eq!((at(0, 0), at(39, 39), at(39, 0)), (red, white, red));
    // Two that have no room beside each other are both less.
    let css =
        "div { height: 100px; width: 60px; background: #fe0000; border-radius: 60px 60px 0 0 }";
    let round = page(css, "<div></div>")
        .layout
        .paints
        .iter()
        .find_map(|p| match p {
            Paint::Box { round, .. } => Some(*round),
            _ => None,
        });
    assert_eq!(round, Some(Round::of([30, 30, 0, 0])));
}

#[test]
fn lines_are_whole_or_in_pieces_and_go_round_without_taking_room() {
    let css = "div { width: 100px; height: 40px; border-bottom: 2px dashed #fe0000 }";
    let at = painted(&page(css, "<div></div>"));
    let row: Vec<bool> = (0..100).map(|x| at(x, 41) == (0xfe, 0, 0)).collect();
    let turns = row.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(row[0] && row[99] && turns > 10, "{turns}");
    let css = "div { width: 100px; height: 40px; border: 6px double #fe0000 }";
    let at = painted(&page(css, "<div></div>"));
    assert_eq!(
        (at(50, 0), at(50, 3), at(50, 5)),
        ((0xfe, 0, 0), (255, 255, 255), (0xfe, 0, 0))
    );
    let css = "div { margin: 20px; width: 100px; height: 40px; outline: 2px solid #fe0000; outline-offset: 3px }";
    let shown = page(css, "<div></div><p>x</p>");
    let line = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Box {
            rect,
            border: [2, 2, 2, 2],
            strokes: [Stroke::Solid, ..],
            ..
        } => Some(*rect),
        _ => None,
    });
    assert_eq!(line, Some(PxRect::new(15, 15, 110, 50)));
}

#[test]
fn lines_of_words_fill_the_room_when_they_are_to() {
    let css = "p { width: 200px; margin: 0; text-align: justify; line-height: 20px }";
    let shown = page(
        css,
        "<p>en to tre fire fem seks sju åtte ni ti elleve tolv tretten fjorten</p>",
    );
    let mut ends: Vec<(i32, i32)> = Vec::new();
    for p in &shown.layout.paints {
        if let Paint::Text {
            x, width, baseline, ..
        } = p
        {
            match ends.last_mut() {
                Some(last) if last.0 == *baseline => last.1 = x + width,
                _ => ends.push((*baseline, x + width)),
            }
        }
    }
    assert!(ends.len() > 2);
    let (last, full) = ends.split_last().expect("lines");
    assert!(full.iter().all(|e| (190..=202).contains(&e.1)), "{ends:?}");
    assert!(last.1 < 190, "the last is as it is: {ends:?}");
    let shown = page("p { margin: 0; text-indent: 30px }", "<p>inn</p>");
    assert_eq!(at(&shown, "inn").0, 30);
}

#[test]
fn a_space_before_a_part_of_a_line_is_not_in_it() {
    let shown = page(
        "mark { background: #fe0000 }",
        "<p>foran <mark>x</mark> etter</p>",
    );
    let mark = one(&shown, RED);
    assert_eq!(mark.0, at(&shown, "x").0);
    assert!(at(&shown, "foran").0 < mark.0 - 30);
    assert_eq!(words(&shown.layout), "foran x etter");
    // One that goes on has lines only where it begins and ends.
    let css = "p { width: 90px } b { border: 2px solid #fe0000 }";
    let shown = page(css, "<p><b>aaaaaa bbbbbb cccccc</b></p>");
    let sides: Vec<(i32, i32)> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Box { border, .. } => Some((border[3], border[1])),
            _ => None,
        })
        .collect();
    assert!(
        sides.len() > 1 && sides[0] == (2, 0) && sides[sides.len() - 1] == (0, 2),
        "{sides:?}"
    );
}

#[test]
fn words_have_shadows() {
    let shown = page(
        "p { margin: 0; text-shadow: 1px 2px #fe0000 }",
        "<p>ord</p>",
    );
    let (x, base) = at(&shown, "ord");
    let shade = shown.layout.paints.iter().position(|p| {
        let ink = (Color::rgb(0xfe, 0, 0), 255);
        matches!(p, Paint::Haze { x: a, baseline: b, ink: i, blur: 0, .. }
            if (*a, *b) == (x + 1, base + 2) && *i == ink)
    });
    let words = shown
        .layout
        .paints
        .iter()
        .position(|p| matches!(p, Paint::Text { .. }));
    assert!(shade.is_some() && shade < words);
}

#[test]
fn a_box_has_the_shape_it_says() {
    let css = "main { display: grid; width: 640px; grid-template-columns: 1fr 1fr } main > div { aspect-ratio: 16 / 9; background: #fe0000 }\
               b { position: absolute }";
    let shown = page(css, "<main><div></div></main>");
    assert_eq!(one(&shown, RED), (0, 0, 320, 180));
    // Also with something in it, and higher when that is.
    let shown = page(css, "<main><div><b>Ny</b></div></main>");
    assert_eq!(one(&shown, RED).3, 180);
    let css = "div { width: 160px; aspect-ratio: 16 / 9; background: #fe0000 } i { display: block; height: 150px }";
    assert_eq!(one(&page(css, "<div>ord</div>"), RED).3, 90);
    assert_eq!(one(&page(css, "<div><i></i></div>"), RED).3, 150);
}

#[test]
fn what_stands_in_is_kept_before_marked_words() {
    for (how, body) in [
        ("pre { margin: 0 }", "<pre>a\n    <b>for</b> x</pre>"),
        (
            "pre { margin: 0 }",
            "<pre>a\n<span>    <b>for</b></span></pre>",
        ),
        (
            "p { margin: 0; white-space: pre-wrap; font-family: monospace }",
            "<p>a\n    <b>for</b></p>",
        ),
    ] {
        let shown = page(how, body);
        let one = page(how, &body.replace("    ", " "));
        assert!(at(&shown, "for").0 > at(&one, "for").0 * 3, "{body}");
        assert!(at(&one, "for").0 > 4);
    }
    // Between blocks the same spaces are nothing.
    let css = "div { white-space: pre-wrap; background: #fe0000 } p { margin: 0; height: 20px }";
    assert_eq!(one(&page(css, "<div><p></p>   <p></p></div>"), RED).3, 40);
}

#[test]
fn a_table_is_as_wide_as_it_says_with_its_edges() {
    let css = "table { width: 100%; border: 5px solid; padding: 20px; background: #fe0000 }";
    assert_eq!(one(&page(css, "<table><tr><td>x</table>"), RED).2, 800);
}

#[test]
fn words_straight_in_a_table_are_in_a_cell() {
    let css = "div { display: table; margin: auto; padding: 10px; background: #fe0000; line-height: 20px }\
               p { margin: 0; background: #0000fe }";
    let shown = page(css, "<div>Noen ord her</div>");
    let ground = one(&shown, RED);
    let words = at(&shown, "Noen ord her");
    assert!(
        ground.0 > 300 && ground.0 < words.0 && ground.3 == 40,
        "{ground:?} {words:?}"
    );
    let shown = page(css, "<div><p>en</p><p>to</p></div>");
    let all = boxes(&shown, BLUE);
    assert!(all[0].0 == all[1].0 && all[0].1 + 20 == all[1].1, "{all:?}");
}

#[test]
fn long_words_are_whole_unless_they_may_be_divided() {
    let count = |css: &str, wide: i32| {
        let shown = sized(css, "<p>Sentralbordet</p>", wide);
        shown
            .layout
            .paints
            .iter()
            .filter(|p| matches!(p, Paint::Text { .. }))
            .count()
    };
    assert_eq!(count("p { width: 60px }", 800), 1);
    assert_eq!(count("p { width: 60px; overflow-wrap: anywhere }", 800), 2);
    assert_eq!(count("p { width: 60px; word-break: break-word }", 800), 2);
    // One that would go out of the window is divided all the same.
    assert!(count("p { font-size: 60px }", 200) > 1);
}

#[test]
fn cells_that_share_lines_are_not_painted_over_each_other() {
    let css = "table { border-collapse: collapse } td { height: 20px; width: 50px; padding: 0; background: rgba(0, 0, 0, .5) }";
    let shown = page(css, "<table><tr><td><td><tr><td><td></table>");
    let at = painted(&shown);
    let first = at(5, 5);
    for n in 0..95 {
        assert_eq!(at(n, 5), first, "{n}");
    }
    for n in 0..38 {
        assert_eq!(at(5, n), first, "down {n}");
    }
}

#[test]
fn a_shadow_may_be_inside() {
    let css = "div { width: 60px; height: 40px; border-radius: 10px; background: #00f; box-shadow: inset 0 0 0 2px #f00, inset 0 -5px #0f0 }";
    let at = painted(&page(css, "<div></div>"));
    let (red, green, blue, white) = ((255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 255));
    assert_eq!(
        (at(30, 1), at(1, 20), at(30, 20), at(0, 0)),
        (red, red, blue, white)
    );
    assert_eq!((at(30, 36), at(30, 39)), (green, red));
    let css =
        "div { width: 60px; height: 60px; background: #fff; box-shadow: inset 0 0 10px #000 }";
    let at = painted(&page(css, "<div></div>"));
    assert!(at(30, 0).0 < at(30, 5).0 && at(30, 5).0 < at(30, 30).0 && at(30, 30) == white);
}

#[test]
fn what_can_be_opened_has_a_mark_unless_the_page_takes_it_away() {
    let marks = |css: &str| {
        let shown = page(css, "<details><summary>Spørsmål</summary>svar</details>");
        assert!(!words(&shown.layout).contains("svar"));
        shown
            .layout
            .paints
            .iter()
            .filter(|p| matches!(p, Paint::Box { .. }))
            .count()
    };
    assert_eq!(marks(""), 1);
    assert_eq!(marks("summary { list-style: none }"), 0);
    assert_eq!(marks("summary { display: flex }"), 0);
}

#[test]
fn the_arrow_of_what_can_be_opened_points_the_way_it_is() {
    // Where it is dark: its first and last column and row, and how high the two columns are.
    let arrow = |more: &str| {
        let css = "body { font-size: 16px; line-height: 20px } summary { color: #000 }";
        let body = format!("<details {more}><summary><i></i></summary></details>");
        let at = painted(&page(css, &body));
        let dark = |x: i32, y: i32| at(x, y).0 < 128;
        let column = |x: i32| (0..20).filter(|&y| dark(x, y)).count() as i32;
        let columns: Vec<i32> = (0..800).filter(|&x| column(x) > 0).collect();
        let rows = (0..20).filter(|&y| (0..800).any(|x| dark(x, y))).count() as i32;
        let (first, last) = (columns[0], columns[columns.len() - 1]);
        (first, last - first + 1, rows, column(first), column(last))
    };
    let (left, wide, high, first, last) = arrow("");
    assert!(
        left == 0 && (8..=9).contains(&wide) && (9..=11).contains(&high),
        "{wide} {high}"
    );
    assert!(first > 7 && last < 4, "{first} {last}");
    let (left, wide, high, first, last) = arrow("open");
    assert!(
        left == 0 && (9..=11).contains(&wide) && (8..=9).contains(&high),
        "{wide} {high}"
    );
    assert!(first < 4 && last < 4, "{first} {last}");
    let (left, wide, _, first, last) = arrow("dir=rtl");
    assert!(
        left + wide == 800 && first < 4 && last > 7,
        "{left} {wide} {first} {last}"
    );
}

#[test]
fn columns_are_as_wide_as_the_page_says_of_them() {
    let css = "table { border-spacing: 0; width: 700px } td { padding: 0; height: 9px } .a { background: #fe0000 } .b { background: #0000fe }";
    let body = "<table><colgroup><col style='width:200px'><col></colgroup><tr><td class=a>x<td class=b>y</table>";
    let shown = page(css, body);
    assert_eq!((one(&shown, RED).2, one(&shown, BLUE).2), (200, 500));
    // Fixed: what is in them does not count.
    let css = format!("{css} table {{ table-layout: fixed }}");
    let body =
        "<table><tr><td class=a>x<td class=b>mange lange ord her<td style='width:100px'></table>";
    let shown = page(&css, body);
    assert_eq!((one(&shown, RED).2, one(&shown, BLUE).2), (300, 300));
}

#[test]
fn a_box_in_a_line_stands_on_its_last_line() {
    let css = "span { display: inline-block; line-height: 20px }";
    let shown = page(css, "<span>en<br>to</span><span>ved</span>");
    assert_eq!(at(&shown, "to").1, at(&shown, "ved").1);
    assert_eq!(at(&shown, "en").1 + 20, at(&shown, "to").1);
}

#[test]
fn marks_that_end_in_another_order_go_on() {
    let shown = page("", "<p><i>a <b>b</i> c</b> d</p>");
    let bold = |said: &str| {
        let found = shown.layout.paints.iter().find_map(|p| match p {
            Paint::Text {
                text, bold, face, ..
            } if text.trim() == said => Some((*bold, face.italic)),
            _ => None,
        });
        found.expect("words")
    };
    assert_eq!(
        (bold("b"), bold("c"), bold("d")),
        ((true, true), (true, false), (false, false))
    );
    let shown = page("", "<p>nytt<div>inni</p>etter</div>");
    assert!(at(&shown, "etter").1 > at(&shown, "inni").1);
}

#[test]
fn a_word_goes_below_what_floats_when_there_is_no_room_beside_it() {
    let css = "main { width: 200px } i { float: left; width: 150px; height: 60px } p { margin: 0; line-height: 20px }";
    let shown = page(css, "<main><i></i><p>Sentralbordet svarer</p></main>");
    assert!(at(&shown, "Sentralbordet svarer").1 > 60);
    assert_eq!(at(&shown, "Sentralbordet svarer").0, 0);
}

#[test]
fn margins_that_share_the_room_keep_a_box_from_being_stretched() {
    let css = "main { display: flex; height: 100px } p { width: 50px; margin: auto 0; background: #fe0000; line-height: 20px }";
    assert_eq!(
        one(&page(css, "<main><p>x</p></main>"), RED),
        (0, 40, 50, 20)
    );
}

#[test]
fn what_has_something_in_it_weighs_as_that() {
    let css = "div:has(.x) { color: #fe0000 } div { color: #0000fe } div:has(i) { color: #00fe00 }";
    let shown = page(css, "<div><b class=x>ord</b><i>i</i></div>");
    let ink = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Text { text, color, .. } if text == "ord" => Some(*color),
        _ => None,
    });
    assert_eq!(ink, Some(Color::rgb(0xfe, 0, 0)));
}

#[test]
fn a_cell_over_two_columns_gives_both_more_room() {
    // The words across need more than those in the columns below.
    let css = "table { border-spacing: 0 } td { padding: 0; line-height: 20px }";
    let body = "<table><tr><td colspan=2>Overskrift over begge spaltene<tr><td>a<td>b</table>";
    let shown = page(css, body);
    assert_eq!(shown.layout.height, 40);
    assert!(at(&shown, "b").0 > 60);
}

#[test]
fn a_shape_is_stretched_in_a_row() {
    let css = "main { display: flex } div { width: 100px; aspect-ratio: 1; background: #fe0000 } p { margin: 0; height: 150px }";
    assert_eq!(
        one(&page(css, "<main><div></div><p></p></main>"), RED),
        (0, 0, 100, 150)
    );
}

#[test]
fn lists_in_lists_have_other_marks() {
    let marks = |body: &str| {
        let shown = page("", body);
        let each = shown.layout.paints.iter().filter_map(|p| match p {
            Paint::Box {
                rect, fill, border, ..
            } => Some((rect.w, border[0], fill.1)),
            _ => None,
        });
        (words(&shown.layout), each.collect::<Vec<_>>())
    };
    let (said, drawn) = marks("<ul><li>a<ul><li>b<ul><li>c</ul></ul></ul>");
    assert_eq!(said, "abc");
    // A dot, a ring, and then a square.
    assert_eq!(drawn, [(5, 0, 255), (5, 1, 0), (5, 0, 255)]);
}

#[test]
fn a_blend_is_where_it_says_and_as_large() {
    let (red, white) = ((255, 0, 0), (255, 255, 255));
    let css = "div { width: 100px; height: 40px; background: linear-gradient(#f00, #f00) 0 100% / 100% 2px no-repeat }";
    let at = painted(&page(css, "<div></div>"));
    assert_eq!((at(50, 37), at(50, 38), at(99, 39)), (white, red, red));
    let css = "div { width: 100px; height: 40px; background-image: linear-gradient(#f00, #f00);\
               background-size: 40px 4px; background-repeat: no-repeat; background-position: right 10px bottom 6px }";
    let at = painted(&page(css, "<div></div>"));
    assert_eq!(
        (at(50, 30), at(89, 33), at(90, 30), at(49, 30), at(60, 29)),
        (red, red, white, white, white)
    );
    // In the middle, and only one across but many down.
    let css = "div { width: 100px; height: 40px; background: linear-gradient(#f00, #f00) center / 10px 10px repeat-y }";
    let at = painted(&page(css, "<div></div>"));
    assert_eq!(
        (at(45, 0), at(54, 39), at(44, 20), at(55, 20)),
        (red, red, white, white)
    );
    // Dots on a colour, two layers each of its own size.
    let css = "div { width: 48px; height: 24px; background: linear-gradient(#0f0, #0f0) 0 0 / 4px 4px no-repeat,\
               radial-gradient(#f00 2px, transparent 2px) 0 0 / 12px 12px #00f }";
    let at = painted(&page(css, "<div></div>"));
    let (green, blue) = ((0, 255, 0), (0, 0, 255));
    assert_eq!(
        (at(1, 1), at(5, 5), at(18, 18), at(11, 11)),
        (green, red, red, blue)
    );
}

#[test]
fn cards_that_share_their_rows_are_as_high_as_what_is_in_them() {
    // The gap is that of the grid around, unless the card says another; a grid further in
    // has rows of its own, which are not those of the card.
    let card = "<article><header></header><section><p>a</p><p><u><s></s><s></s></u></p></section></article>";
    let css = "main { display: grid; grid-template-columns: 100px 100px; align-items: start; gap: 16px }\
               article { display: grid; grid-row: span 3; grid-template-rows: subgrid; background: #fe0000 }\
               header { height: 50px } section { display: grid; grid-row: span 2; grid-template-rows: subgrid; margin: 10px }\
               p { margin: 0; line-height: 20px; height: 20px; background: #00fe00 } u { display: grid } s { height: 15px }";
    let both = format!("<main>{card}{card}</main>");
    let shown = page(css, &both);
    let tall: Vec<i32> = boxes(&shown, RED).iter().map(|b| b.3).collect();
    assert_eq!(tall, [50 + 16 + 10 + 20 + 16 + 20 + 10; 2]);
    let shown = page(&format!("{css} article {{ row-gap: 0 }}"), &both);
    let tall: Vec<i32> = boxes(&shown, RED).iter().map(|b| b.3).collect();
    assert_eq!(tall, [50 + 10 + 20 + 20 + 10; 2]);
    let tops: Vec<i32> = boxes(&shown, GREEN).iter().map(|b| b.1).collect();
    assert_eq!(tops, [60, 80, 60, 80]);
    // The same across, with room round it and less between than the grid around has.
    let css = "main { display: grid; grid-template-columns: repeat(3, auto); gap: 20px; justify-content: start }\
               div { display: grid; grid-column: span 3; grid-template-columns: subgrid; column-gap: 4px; padding: 0 6px }\
               b { height: 9px; background: #fe0000 } b, i { width: 50px }";
    let shown = page(css, "<main><div><b></b><b></b><b></b></div></main>");
    let lefts: Vec<i32> = boxes(&shown, RED).iter().map(|b| b.0).collect();
    assert_eq!(lefts, [6, 60, 114]);
}

#[test]
fn a_choice_that_fills_its_box_still_says_how_wide_it_would_be() {
    let wide = |more: &str| {
        let css = "div { float: left; background: #fe0000 } select { font-size: 16px }";
        let all = "<option>Kort<option>Veldig mye lengre valg";
        let body = format!("<div><select style='{more}'>{all}</select></div>");
        one(&page(css, &body), RED).2
    };
    assert!(wide("") > 100);
    assert_eq!(wide("width: 100%"), wide(""));
    assert_eq!(
        wide("width: 100%; appearance: none"),
        wide("appearance: none")
    );
}

#[test]
fn a_grid_among_words_is_as_wide_as_its_tracks() {
    let css = "span { display: inline-grid; background: #fe0000 } p { margin: 0 }";
    let wide = |more: &str| {
        let body = format!("<p>A <span style='{more}'><u>1</u><u>2</u></span> slutt</p>");
        let shown = page(css, &body);
        let own = one(&shown, RED);
        assert!(at(&shown, "slutt").0 >= own.0 + own.2, "{more}");
        own.2
    };
    assert_eq!(wide("grid-template-columns: 20px 20px"), 40);
    assert_eq!(wide("grid-template-columns: 20px 20px; gap: 7px"), 47);
    assert_eq!(
        wide("grid-template-columns: repeat(2, minmax(30px, 1fr))"),
        60
    );
    let two = wide("grid-auto-flow: column");
    assert!(two > wide("") && two < 40, "{two}");
    // One over several tracks needs no more than they and the gaps between them have.
    let css = "main { display: inline-grid; grid-template-columns: auto auto; gap: 30px; background: #fe0000 }\
               b { width: 100px; height: 5px } i { grid-column: span 2; width: 230px; height: 5px }";
    let shown = page(css, "<main><b></b><b></b><i></i></main>");
    assert_eq!(one(&shown, RED).2, 230);
    let css = css.replace("width: 230px", "width: 290px");
    assert_eq!(
        one(&page(&css, "<main><b></b><b></b><i></i></main>"), RED).2,
        290
    );
}

#[test]
fn a_row_among_words_has_room_for_its_gaps() {
    let css = "span { display: inline-flex; gap: 25px; background: #fe0000 } b { width: 40px; height: 5px }";
    assert_eq!(
        one(&page(css, "<span><b></b><b></b><b></b></span>"), RED).2,
        170
    );
}

#[test]
fn a_word_may_be_divided_where_the_page_says() {
    let lines = |body: &str, wide: i32| -> Vec<String> {
        let shown = page(
            &format!("div {{ width: {wide}px }}"),
            &format!("<div>{body}</div>"),
        );
        let mut out: Vec<(i32, String)> = Vec::new();
        for p in &shown.layout.paints {
            if let Paint::Text { text, baseline, .. } = p {
                match out.last_mut() {
                    Some(last) if last.0 == *baseline => last.1.push_str(text),
                    _ => out.push((*baseline, text.clone())),
                }
            }
        }
        out.into_iter().map(|l| l.1).collect()
    };
    assert_eq!(
        lines("Personvern&shy;erklæring", 120),
        ["Personvern-", "erklæring"]
    );
    assert_eq!(
        lines("Personvern&shy;erklæring", 400),
        ["Personvernerklæring"]
    );
    assert_eq!(
        lines("Personvern<wbr>erklæring", 120),
        ["Personvern", "erklæring"]
    );
    assert_eq!(
        lines("Personvern<wbr>erklæring", 400),
        ["Personvernerklæring"]
    );
    assert_eq!(
        lines("Personvern&#8203;erklæring", 120),
        ["Personvern", "erklæring"]
    );
}

#[test]
fn what_is_in_a_cell_stands_where_it_says() {
    let css = "td { height: 100px; line-height: 20px; padding: 0 } table { border-spacing: 0 }";
    let base = |cell: &str| {
        let shown = page(css, &format!("<table><tr><td {cell}>x</table>"));
        at(&shown, "x").1
    };
    let top = base("valign=top");
    assert!(top < 20);
    assert_eq!((base(""), base("valign=bottom")), (top + 40, top + 80));
    assert_eq!(base("style='vertical-align: bottom'"), top + 80);
    // The older way to put something in the middle.
    let css = "div { display: table; height: 80px; line-height: 20px } p { display: table-cell; vertical-align: middle }";
    let y = at(&page(css, "<div><p>x</p></div>"), "x").1;
    assert!((40..50).contains(&y), "{y}");
    // And what stands over a table may stand under it.
    let css = "caption { caption-side: bottom } table { background: #fe0000; border-spacing: 0 } td { height: 30px }";
    let shown = page(css, "<table><caption>under</caption><tr><td>x</table>");
    let ground = one(&shown, RED);
    assert!(ground.1 == 0 && at(&shown, "under").1 > ground.3);
}

#[test]
fn a_shape_with_only_a_height_has_a_width() {
    let css = "main { display: flex } main div { aspect-ratio: 2 / 1; height: 40px; background: #fe0000 }\
               b { display: inline-block; height: 40px; aspect-ratio: 1; background: #0000fe }";
    let shown = page(css, "<main><div></div></main><b></b>");
    assert_eq!((one(&shown, RED).2, one(&shown, BLUE).2), (80, 40));
}

#[test]
fn the_first_letter_may_look_otherwise() {
    let css = "p { margin: 0; width: 300px } p::first-letter { float: left; font-size: 60px; color: #fe0000 }";
    let body = "<p>«Det var en gang et rike med fjorder og fjell, der alle gikk på ski hele vinteren lang og ingen ville hjem før våren kom</p><p></p>";
    let shown = page(css, body);
    let large = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Text {
            text,
            px: 60,
            width,
            ..
        } => Some((text.clone(), *width)),
        _ => None,
    });
    let (text, wide) = large.expect("a large letter");
    assert_eq!(text, "«D");
    // The words begin beside it, and go on under it.
    let begins = shown.layout.paints.iter().filter_map(|p| match p {
        Paint::Text { x, px: 16, .. } => Some(*x),
        _ => None,
    });
    let begins: Vec<i32> = begins.collect();
    assert!(begins[0] >= wide && begins.contains(&0), "{begins:?}");
    assert_eq!(words(&shown.layout).matches('D').count(), 1);
    // Also when it stands in something, and as part of the line when it does not float.
    let css = "p::first-letter { color: #fe0000 }";
    assert_eq!(words(&page(css, "<p><b>Hei</b> du</p>").layout), "Hei du");
}

#[test]
fn the_page_says_what_stands_before_the_items() {
    let shown = page(
        "ul { list-style: '→ ' } li::marker { color: #fe0000; font-weight: 700 }",
        "<ul><li>en</ul>",
    );
    let mark = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Text {
            text, color, bold, ..
        } if text == "→" => Some((color.r, *bold)),
        _ => None,
    });
    assert_eq!(mark, Some((0xfe, true)));
}

#[test]
fn boxes_in_a_line_stand_at_its_top_and_bottom() {
    let css = "p { margin: 0 } b { display: inline-block; width: 10px } .a { height: 60px }\
               .t { height: 20px; vertical-align: top; background: #fe0000 } .b { height: 20px; vertical-align: bottom; background: #0000fe }";
    let shown = page(css, "<p>x<b class=a></b><b class=t></b><b class=b></b></p>");
    let high = shown.layout.height;
    assert_eq!((one(&shown, RED).1, one(&shown, BLUE).1), (0, high - 20));
}

#[test]
fn the_line_under_words_does_not_go_into_boxes_among_them() {
    let css = "a { text-decoration: underline } a::after { content: '/'; display: inline-block }";
    let shown = page(css, "<a>ord</a>");
    let lined = |said: &str| {
        let found = shown.layout.paints.iter().find_map(|p| match p {
            Paint::Text {
                text, underline, ..
            } if text == said => Some(*underline),
            _ => None,
        });
        found.expect("words")
    };
    assert_eq!((lined("ord"), lined("/")), (true, false));
}

#[test]
fn margins_that_pull_back_count_with_those_they_meet() {
    let css = "div { height: 10px } .a { margin-bottom: 30px; background: #fe0000 } .b { margin-top: -12px; background: #0000fe }";
    assert_eq!(
        one(&page(css, "<div class=a></div><div class=b></div>"), BLUE).1,
        28
    );
    let css = "div { height: 10px } .a { margin-bottom: -4px; background: #fe0000 } .b { margin-top: -7px; background: #0000fe }";
    assert_eq!(
        one(&page(css, "<div class=a></div><div class=b></div>"), BLUE).1,
        3
    );
}

#[test]
fn a_box_round_mixed_letters_is_wide_enough_for_them() {
    for px in 11..40 {
        let css = format!("span {{ display: inline-block; font-size: {px}px }}");
        let body = "<span>Vi <b>har</b> <i>nye</i> ord, <a href=x>lenke</a> <b>og <i>mer</i></b> her.</span>";
        let shown = sized(&css, body, 3000);
        let lines: Vec<i32> = shown
            .layout
            .paints
            .iter()
            .filter_map(|p| match p {
                Paint::Text { baseline, .. } => Some(*baseline),
                _ => None,
            })
            .collect();
        assert!(lines.iter().all(|l| *l == lines[0]), "{px}: {lines:?}");
    }
}

#[test]
fn a_box_goes_below_only_the_side_it_says() {
    let css = "div { width: 100px } .l { float: left; height: 80px } .r { float: right; height: 10px; background: #fe0000 }\
               p { margin: 0; background: #0000fe; height: 10px }";
    let of = |clear: &str, what: &str| {
        let body =
            format!("<div class=l></div><div class=r style='{clear}'></div><p style='{what}'></p>");
        let shown = page(css, &body);
        (one(&shown, RED).1, one(&shown, BLUE).1)
    };
    assert_eq!(of("clear: right", ""), (0, 0));
    assert_eq!(of("clear: left", "").0, 80);
    assert_eq!(of("", "clear: right").1, 10);
    assert_eq!((of("", "clear: left").1, of("", "clear: both").1), (80, 80));
}

#[test]
fn a_new_line_begins_with_no_space() {
    let css = "div { width: 150px } sup { font-size: 10px }";
    let shown = page(css, "<div>abc def ghi jkl mn<b>opqr</b> stu</div>");
    let mut lines: Vec<(i32, i32)> = Vec::new();
    for p in &shown.layout.paints {
        if let Paint::Text {
            x, baseline, text, ..
        } = p
        {
            assert!(!(text.starts_with(' ') && *x == 0), "{text:?}");
            if lines.last().is_none_or(|l| l.0 != *baseline) {
                lines.push((*baseline, *x));
            }
        }
    }
    assert!(
        lines.len() == 2 && lines.iter().all(|l| l.1 == 0),
        "{lines:?}"
    );
}

#[test]
fn lines_of_several_widths_follow_the_corners() {
    let css = "div { width: 100px; height: 60px; background: #eee; border: 1px solid #aaa; border-left: 4px solid #06c; border-radius: 12px }";
    let at = painted(&page(css, "<div></div>"));
    let gray = |c: (u8, u8, u8)| c.0 == c.1 && c.1 == c.2;
    assert_eq!(
        (at(1, 30), at(3, 30), at(4, 30)),
        ((0, 0x66, 0xcc), (0, 0x66, 0xcc), (0xee, 0xee, 0xee))
    );
    assert_eq!(
        (at(104, 30), at(50, 0), at(50, 61)),
        ((0xaa, 0xaa, 0xaa), (0xaa, 0xaa, 0xaa), (0xaa, 0xaa, 0xaa))
    );
    // Along the bend at the right there is a line all the way.
    for step in 0..12 {
        let row = (90..105)
            .map(|x| at(x, step))
            .find(|c| gray(*c) && c.0 < 0xe0);
        assert!(row.is_some(), "{step}");
    }
    assert_eq!((at(104, 0), at(0, 0)), ((255, 255, 255), (255, 255, 255)));
}

#[test]
fn words_show_the_blend_behind_them() {
    let css = "h1 { margin: 0; width: 400px; background: linear-gradient(90deg, #00f, #f00); -webkit-background-clip: text; color: transparent }";
    let inks = |shown: &Shown| -> Vec<(i32, u8, u8)> {
        let each = shown.layout.paints.iter().filter_map(|p| match p {
            Paint::Text { x, color, .. } => Some((*x, color.r, color.b)),
            _ => None,
        });
        each.collect()
    };
    let all = inks(&page(css, "<h1>Fra blått til mot rødt</h1>"));
    assert!(all.len() > 10 && all[0].2 > 240 && all[0].1 < 20, "{all:?}");
    assert!(
        all.windows(2)
            .all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1 && w[0].2 >= w[1].2)
    );
    // Also in a part of a line, and words beside it are as they were.
    let css = "b { background: linear-gradient(90deg, #00f, #f00); background-clip: text; -webkit-text-fill-color: transparent }";
    let all = inks(&page(css, "<p>Send <b>raskt</b> nå</p>"));
    assert_eq!((all[0].1, all[0].2), (0, 0));
    let lit: Vec<_> = all.iter().filter(|i| i.1 > 0 || i.2 > 0).collect();
    let (first, last) = (lit[0], lit[lit.len() - 1]);
    assert!(first.2 > 180 && last.1 > 180, "{all:?}");
}

#[test]
fn a_bend_may_be_longer_than_it_is_high() {
    let css = "div { width: 200px; height: 60px; background: #fe0000; border-radius: 50% }";
    let at = painted(&page(css, "<div></div>"));
    let (red, white) = ((0xfe, 0, 0), (255, 255, 255));
    // On an ellipse: at a quarter of the way in, half the height is outside.
    assert_eq!((at(0, 30), at(100, 0), at(100, 59)), (red, red, red));
    assert_eq!(
        (at(25, 8), at(25, 12), at(174, 47), at(174, 52)),
        (white, red, red, white)
    );
    let css = "div { width: 200px; height: 60px; background: #fe0000; border-radius: 80px / 20px }";
    let round = page(css, "<div></div>")
        .layout
        .paints
        .iter()
        .find_map(|p| match p {
            Paint::Box { round, .. } => Some(*round),
            _ => None,
        });
    assert_eq!(
        round,
        Some(Round {
            wide: [80; 4],
            tall: [20; 4]
        })
    );
}

#[test]
fn words_on_light_ground_are_seen_by_their_haze() {
    let css = "p { margin: 20px; font-size: 40px; color: #fff; text-shadow: 0 2px 6px #000 }";
    let shown = page(css, "<p>ORD</p>");
    let at = painted(&shown);
    let mut darkest = 255;
    let mut some = 0;
    for y in 5..68 {
        for x in 10..130 {
            darkest = darkest.min(at(x, y).0);
            some += i32::from(at(x, y).0 < 250);
        }
    }
    assert!(darkest < 170 && some > 1500, "{darkest} {some}");
    // Softly out to nothing.
    assert_eq!(at(300, 40), (255, 255, 255));
}

#[test]
fn a_table_has_one_frame_and_room_for_the_lines_of_its_rows() {
    let css = "table { border-collapse: collapse; border: 1px solid #fe0000 } td { border: 1px solid #0000fe; padding: 4px }";
    let shown = page(css, "<table><tr><td>x<td>y</table>");
    let edge = shown.layout.paints.iter().any(
        |p| matches!(p, Paint::Box { lines, border, .. } if border[0] > 0 && lines[0].0.r == 0xfe),
    );
    assert!(!edge, "the cells have it");
    let css = "table { border-collapse: collapse } td { padding: 0; height: 20px; line-height: 20px } tr { border-bottom: 3px solid }";
    assert_eq!(
        page(css, "<table><tr><td>x<tr><td>y</table>").layout.height,
        46
    );
    // What fills a cell over two columns fills it all.
    let css =
        "table { width: 200px; border-spacing: 3px } div { height: 20px; background: #fe0000 }";
    let shown = page(
        css,
        "<table><tr><td colspan=2><div></div><tr><td>x<td>yyyyy yyyy</table>",
    );
    assert_eq!(one(&shown, RED).2, 192);
}

#[test]
fn a_tab_stands_over_the_line_under_it() {
    let css = "ul { display: flex; margin: 0; padding: 0; list-style: none; border-bottom: 1px solid #fe0000 }\
               a { display: block; margin-bottom: -1px; height: 30px; background: #0000fe }";
    let shown = page(css, "<ul><li><a>Fane</a></li></ul>");
    assert_eq!((one(&shown, BLUE).3, shown.layout.height), (30, 30));
}

#[test]
fn what_is_too_wide_gives_way_by_its_size() {
    let css = "main { display: flex; width: 300px } p { margin: 0; height: 5px } .a { width: 100px; background: #fe0000 } .b { width: 400px; background: #0000fe }";
    let shown = page(css, "<main><p class=a></p><p class=b></p></main>");
    assert_eq!((one(&shown, RED).2, one(&shown, BLUE).2), (60, 240));
    // Shares of less than one take only that much of the room.
    let css = "main { display: flex; width: 300px } p { margin: 0; height: 5px; width: 100px } .a { flex-grow: .25; background: #fe0000 }";
    assert_eq!(one(&page(css, "<main><p class=a></p></main>"), RED).2, 150);
}

#[test]
fn a_cell_covers_only_the_rows_it_says() {
    let css =
        "table { border-spacing: 0 } td { padding: 0; height: 20px } .a { background: #fe0000 }";
    let body = "<table><tr><td rowspan=2 class=a><td>1<tr><td>2<tr><td>3<td>4</table>";
    let shown = page(css, body);
    assert_eq!(one(&shown, RED), (0, 0, one(&shown, RED).2, 40));
    assert_eq!(at(&shown, "3").0, 0);
}

#[test]
fn shares_leave_out_what_is_kept_at_its_least() {
    let css = "main { display: grid; width: 600px; grid-template-columns: 1fr 1fr 1fr } p { margin: 0; height: 5px }\
               .a { width: 400px; background: #fe0000 } .b { background: #0000fe } .c { background: #00fe00 }";
    let shown = page(
        css,
        "<main><p class=a></p><p class=b></p><p class=c></p></main>",
    );
    assert_eq!(
        (one(&shown, BLUE), one(&shown, GREEN)),
        ((400, 0, 100, 5), (500, 0, 100, 5))
    );
}

#[test]
fn a_long_page_is_shown_to_its_end() {
    let row = "<tr><td>1<td><a href=#>navn</a><td>verdi</tr>";
    let body = format!("<table>{}</table><p>SLUTT</p>", row.repeat(3000));
    let shown = page("", &body);
    assert!(words(&shown.layout).ends_with("SLUTT"));
}

#[test]
fn letters_of_no_size_take_no_room_and_are_not_seen() {
    let css = "ul { font-size: 0; margin: 0; padding: 0 } li { display: inline-block; font-size: 16px; width: 50% }\
               .a { background: #0000fe; height: 10px } i { font-size: 0 }";
    let body = "<ul><li class=a></li> <li class=a></li></ul><p><i>borte</i>her</p>";
    let shown = page(css, body);
    let both = boxes(&shown, BLUE);
    assert_eq!(both.len(), 2);
    assert_eq!((both[0].0, both[1].0), (0, 400), "side by side: {both:?}");
    assert_eq!(both[0].1, both[1].1);
    let said = |word: &str| {
        let mut all = shown.layout.paints.iter();
        all.any(|p| matches!(p, Paint::Text { text, .. } if text.contains(word)))
    };
    assert!(said("her") && !said("borte"));
}

#[test]
fn an_empty_box_that_clears_brings_what_follows_below_what_floats() {
    let css = ".l { float: left; width: 50px; height: 40px } .c { clear: both } .n { height: 10px; background: #0000fe }";
    for clearing in ["<div class=c></div>", "<div><div class=c></div></div>"] {
        let body = format!("<div class=l></div>{clearing}<div class=n></div>");
        assert_eq!(one(&page(css, &body), BLUE).1, 40, "{clearing}");
    }
    // The room over one that clears lies beside what floats, and does not move that.
    let css = css.to_string() + ".l { background: #fe0000 } .m { clear: both; margin-top: 30px }";
    let body = "<div><div class=l></div><div class='m n'></div></div>";
    let shown = page(&css, body);
    assert_eq!((one(&shown, RED).1, one(&shown, BLUE).1), (0, 40));
    // Not even when it is larger than that is high.
    let shown = page(&(css + ".m { margin-top: 70px }"), body);
    assert_eq!((one(&shown, RED).1, one(&shown, BLUE).1), (0, 40));
}

#[test]
fn columns_of_equal_shares_stand_side_by_side_at_every_width() {
    let ways = [
        ("i { float: left }", ""),
        ("p { display: flex; flex-wrap: wrap }", ""),
        ("i { display: inline-block }", ""),
        ("i { float: left; margin: 0 1% }", " - 2%"),
        (
            "p { display: flex; flex-wrap: wrap } i { flex: 0 0 auto }",
            "",
        ),
    ];
    for (way, less) in ways {
        for (count, share) in [(3, "33.3333%"), (6, "16.66667%"), (12, "8.33333%")] {
            let css = format!(
                "p {{ margin: 0; font-size: 0 }} i {{ display: block; height: 10px; \
                 background: #0000fe; width: calc({share}{less}) }} {way}"
            );
            let body = format!("<p>{}</p>", "<i></i>".repeat(2 * count));
            for wide in (700..760).step_by(7).chain([801, 805]) {
                let all = boxes(&sized(&css, &body, wide), BLUE);
                let rows: Vec<i32> = all.iter().map(|b| b.1).collect();
                assert_eq!(rows.len(), 2 * count);
                assert!(
                    rows[..count].iter().all(|y| *y == rows[0]),
                    "{way} {count} at {wide}"
                );
                assert!(rows[count] > rows[0]);
                let end = all[count - 1].0 + all[count - 1].2;
                let margin = if less.is_empty() { 0 } else { wide / 100 + 1 };
                assert!((wide - margin - 1..=wide).contains(&end), "{end} of {wide}");
            }
        }
    }
}

#[test]
fn a_cell_with_a_width_is_never_narrower_than_its_words() {
    let css = "table { width: 100%; border-spacing: 0 } td { padding: 0; white-space: nowrap }\
               .a { width: 20px } .b { background: #0000fe }";
    let body = "<table><tr><td class=a>26. desember 2026</td><td class=b>x</td></tr></table>";
    let shown = page(css, body);
    let end = |p: &Paint| match p {
        Paint::Text { x, width, text, .. } if text.contains("2026") => Some(x + width),
        _ => None,
    };
    let end = shown.layout.paints.iter().find_map(end).expect("the date");
    let next = one(&shown, BLUE).0;
    assert!(end > 80 && next >= end && next <= end + 2, "{end} {next}");
}

#[test]
fn headings_of_columns_stand_as_their_table_says() {
    let at = |table: &str, th: &str| {
        let body = format!("<table style='width:400px;{table}'><tr><th {th}>N</th></tr></table>");
        let shown = page("table { border-spacing: 0 } th { padding: 0 }", &body);
        let found = shown.layout.paints.iter().find_map(|p| match p {
            Paint::Text { x, .. } => Some(*x),
            _ => None,
        });
        found.expect("a word")
    };
    assert!(at("", "") > 180);
    assert_eq!(at("text-align:left", ""), 0);
    assert_eq!(at("", "align=left"), 0);
    assert!(at("text-align:right", "") > 380);
}

#[test]
fn a_row_goes_out_over_the_side_also_after_what_floats() {
    let css = ".w { padding: 0 20px } .f::after { content: ''; display: table; clear: both }\
               .l { float: left; height: 30px } .r { display: flex; margin: 0 -15px; height: 10px; background: #0000fe }";
    let body = "<div class=w><div class=f><div class=l>x</div></div><div class=r></div></div>";
    let row = one(&page(css, body), BLUE);
    assert_eq!((row.0, row.1, row.2), (5, 30, 790));
}

#[test]
fn lines_of_half_pixels_come_out_right_together() {
    let css = "p { margin: 0; font: 15px/1.5 sans-serif } div { height: 5px; background: #0000fe }";
    let high = |lines: usize| {
        let body = format!("<p>{}</p><div></div>", ["a"; 20][..lines].join("<br>"));
        one(&page(css, &body), BLUE).1
    };
    assert_eq!((high(1), high(2), high(3), high(20)), (23, 45, 68, 450));
}

#[test]
fn letters_all_as_wide_are_smaller_when_only_their_kind_is_named() {
    let of = |css: &str, body: &str| {
        let shown = page(css, body);
        let sizes = shown.layout.paints.iter().filter_map(|p| match p {
            Paint::Text { px, fine, .. } => Some(px * 256 * u32::from(*fine == 0) + fine),
            _ => None,
        });
        sizes.map(|s| s as f32 / 256.0).collect::<Vec<_>>()
    };
    let nested = "<pre><code>b</code></pre>";
    // As the other browsers have it.
    assert_eq!(of("", "<code>b</code>"), [13.0]);
    assert_eq!(of("", nested), [13.0]);
    assert_eq!(of("body { font-size: 14px }", "<code>b</code>"), [14.0]);
    assert_eq!(of("body { font: 14px serif }", "<code>b</code>"), [14.0]);
    assert_eq!(of("code { font-size: .875em }", nested), [11.375]);
    let own = "pre, code { font-family: Menlo, monospace } code { font-size: .875em }";
    assert_eq!(of(own, nested), [14.0]);
    assert_eq!(of("code { font-family: Menlo, monospace }", nested), [16.0]);
}

#[test]
fn older_pages_have_their_boxes_in_the_middle_and_lists_that_count_down() {
    let css = "hr { border: 0; height: 4px; background: #0000fe } table { width: 100px; height: 9px; background: #fe0000 }";
    let body = "<hr width='50%'><div align=center><table><tr><td></td></tr></table></div>";
    let shown = page(css, body);
    assert_eq!((one(&shown, BLUE).0, one(&shown, RED).0), (200, 350));
    let shown = page("", "<ol reversed><li>a</li><li>b</li><li>c</li></ol>");
    let signs: Vec<&str> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Text { text, .. } if text.ends_with('.') => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(signs, ["3.", "2.", "1."]);
}

#[test]
fn what_is_fixed_stands_by_the_window_and_not_by_the_page_in_it() {
    let css = "main { margin-top: 60px } .h { top: 0; left: 0; right: 0; height: 50px; background: #0000fe }\
               .f { position: fixed } .a { position: absolute }";
    for how in ["f", "a"] {
        let body = format!("<div class='h {how}'></div><main><h1>O</h1></main>");
        assert_eq!(one(&page(css, &body), BLUE), (0, 0, 800, 50), "{how}");
    }
    // Also from inside something that stands somewhere by itself.
    let body = "<main><div class=a style='top:100px;left:30px'><div style='position:relative;left:7px'>\
                <div class='h f'></div></div></div></main>";
    assert_eq!(one(&page(css, body), BLUE), (0, 0, 800, 50));
    // Without a place of its own it stays where it is written.
    let css = ".s { position: fixed; width: 9px; height: 9px; background: #0000fe } main { margin-top: 60px }";
    let body =
        "<main><div style='position:absolute;top:100px;left:30px'><div class=s></div></div></main>";
    assert_eq!(one(&page(css, body), BLUE), (30, 100, 9, 9));
}

#[test]
fn parts_of_a_line_are_moved_with_all_that_is_in_them() {
    let plain = page("", "<p>mc<sup>2</sup> x</p>");
    assert!(at(&plain, "2").1 < at(&plain, "mc").1);
    let css = "sup, sub { position: relative; font-size: 75%; line-height: 0; vertical-align: baseline }\
               sup { top: -.5em } sub { bottom: -.25em } p { margin: 0 }";
    let shown = page(css, "<p>mc<sup>2</sup> x<sub>3</sub></p>");
    let line = at(&shown, "mc").1;
    assert_eq!((at(&shown, "2").1, at(&shown, "3").1), (line - 6, line + 3));
    // Nothing else moves, and what is in it goes along.
    let css =
        "p { margin: 0 } i { background: #0000fe; display: inline-block; width: 5px; height: 5px }";
    let of = |more: &str| {
        let body = format!("<p>a <span style='{more}'>b <b>c</b><i></i></span> d</p>");
        let shown = page(css, &body);
        let each = ["a", "b", "c", "d"].map(|w| at(&shown, w));
        (each, one(&shown, BLUE))
    };
    let (still, moved) = (of(""), of("position:relative;right:-20px;bottom:4px"));
    let by = |a: (i32, i32), b: (i32, i32)| (b.0 - a.0, b.1 - a.1);
    let each = [0, 1, 2, 3].map(|n| by(still.0[n], moved.0[n]));
    assert_eq!(each, [(0, 0), (20, -4), (20, -4), (0, 0)]);
    assert_eq!((moved.1.0 - still.1.0, moved.1.1 - still.1.1), (20, -4));
}

#[test]
fn boxes_are_moved_from_every_side() {
    let of = |how: &str| {
        let css = format!(
            "div {{ position: relative; width: 50px; height: 50px; background: #0000fe; {how} }}"
        );
        let found = one(
            &page(&css, "<p style='margin:0;height:100px'></p><div></div>"),
            BLUE,
        );
        (found.0, found.1)
    };
    assert_eq!(of("left: 10px; top: 5px"), (10, 105));
    assert_eq!(of("right: 10px; bottom: 5px"), (-10, 95));
    // The near side counts when both are said.
    assert_eq!(
        of("left: 1px; right: 10px; top: 2px; bottom: 5px"),
        (1, 102)
    );
}

#[test]
fn what_is_half_seen_is_so_only_once_and_through_all_it_stands_in() {
    let red = |css: &str, body: &str| {
        let shown = page(&(css.to_string() + "p { margin: 0; color: #fff }"), body);
        shown.layout.paints.iter().find_map(|p| match p {
            Paint::Text { color, text, .. } if text.trim() == "x" => Some(color.r),
            _ => None,
        })
    };
    let about = |red: Option<u8>, want: u8| {
        let red = red.expect("the word");
        assert!(red.abs_diff(want) <= 1, "{red} is not {want}");
    };
    // Black on white, half of it.
    for how in [
        "float: right",
        "position: absolute",
        "display: inline-block",
        "display: inline",
        "display: block",
    ] {
        let css = format!("span {{ color: #000; opacity: .5; {how} }}");
        about(red(&css, "<p><span>x</span></p>"), 128);
    }
    let css = "div { display: flex } span { color: #000; opacity: .5 }";
    about(red(css, "<div><span>x</span></div>"), 128);
    // Half of a half.
    let css = "div, b { opacity: .5; color: #000 }";
    about(red(css, "<div><div>x</div></div>"), 191);
    about(red(css, "<div><b><b>x</b></b></div>"), 223);
}

#[test]
fn the_ground_of_a_row_goes_with_its_cells() {
    let css = "table { border-spacing: 0 } td { width: 50px; height: 20px; padding: 0 }";
    let body = "<table><tr style='background:#0000fe'><td rowspan=2></td><td></td></tr>\
                <tr style='background:#fe0000'><td></td></tr></table>";
    let shown = page(css, body);
    assert_eq!(boxes(&shown, BLUE), [(0, 0, 50, 40), (50, 0, 50, 20)]);
    assert_eq!(boxes(&shown, RED), [(50, 20, 50, 20)]);
}

#[test]
fn rules_may_ask_how_wide_the_box_around_is() {
    let css = ".n { width: 200px } .n, .w { container-type: inline-size } p { height: 5px; margin: 0; background: #0000fe }\
               @container (min-width: 500px) { p { background: #fe0000 } }";
    let shown = page(
        css,
        "<div class=n><p></p></div><div class=w><p></p></div><p></p>",
    );
    let narrow = boxes(&shown, BLUE);
    assert_eq!(
        (narrow.len(), narrow[0].1, narrow[1].1),
        (2, 0, 10),
        "{narrow:?}"
    );
    assert_eq!(boxes(&shown, RED), [(0, 5, 800, 5)]);
    // By name, past the nearest; and one that is made wide by a rule of its own kind.
    let css = "main { container: side / inline-size } div { container-type: inline-size; width: 100px }\
               p { height: 5px; margin: 0 } @container side (width >= 500px) { p { background: #fe0000 } div { width: 700px } }\
               @container (min-width: 600px) { i { display: block; height: 3px; background: #0000fe } }";
    let shown = page(css, "<main><div><p></p><i></i></div></main>");
    assert_eq!(one(&shown, RED).2, 700);
    assert_eq!(one(&shown, BLUE).2, 700);
}

#[test]
fn small_things_are_as_other_browsers_have_them() {
    assert!(at(&page("pre { margin: 0 }", "<pre>\na</pre>"), "a").1 < 20);
    let said = |body: &str| words(&page("", body).layout);
    assert!(said("<p lang=nb-NO><q>a</q></p>").contains('«'));
    assert!(said("<p><q>a</q></p>").contains('“'));
    // Room under a box that only clears is kept.
    let css = ".l { float: left; width: 5px; height: 40px } .c { clear: both; margin-bottom: 25px }\
               .n { height: 10px; background: #0000fe }";
    let body = "<div class=l></div><div class=c></div><div class=n></div>";
    assert_eq!(one(&page(css, body), BLUE).1, 65);
    // Less than one whole share takes only so much of the room.
    let css = "div { display: grid; grid-template-columns: .25fr .25fr } p { margin: 0; height: 5px; background: #0000fe }";
    let all = boxes(&page(css, "<div><p></p><p></p></div>"), BLUE);
    assert_eq!(all, [(0, 0, 200, 5), (200, 0, 200, 5)]);
    // Cells with no row around them make one, and what comes between ends it.
    let css = "main { display: table; border-spacing: 0 } i { display: table-cell; width: 30px; height: 10px; background: #0000fe }\
               b { display: table-row } b i { background: #fe0000 }";
    let shown = page(css, "<main><i></i><i></i><b><i></i></b><i></i></main>");
    assert_eq!(
        boxes(&shown, BLUE),
        [(0, 0, 30, 10), (30, 0, 30, 10), (0, 20, 30, 10)]
    );
    assert_eq!(boxes(&shown, RED), [(0, 10, 30, 10)]);
}

#[test]
fn a_mark_on_a_link_stands_by_that_link() {
    let css = "p { margin: 0; padding: 30px } a { position: relative } \
               i { position: absolute; top: 0; right: 0; width: 6px; height: 6px; background: #0000fe }";
    let shown = page(css, "<p>Se <a href=x>Varsler<i></i></a> her</p>");
    let (mark, next) = (one(&shown, BLUE), at(&shown, "her").0);
    assert!(
        mark.1 >= 28 && mark.1 <= 36 && mark.0 > 60 && mark.0 < next,
        "{mark:?} {next}"
    );
}

#[test]
fn a_table_is_as_wide_as_what_is_in_it_whatever_it_says() {
    let css = ".t { float: left; display: table; width: 1px; background: #0000fe } .i { width: 180px; height: 100px }\
               .c { display: table-caption; caption-side: bottom } p { margin: 0 }";
    let body = "<div class=t><div class=i></div><div class=c>Utsikt mot toppen en sommerdag</div></div><p>Fjellet</p>";
    let shown = page(css, body);
    assert_eq!(one(&shown, BLUE).2, 180);
    assert_eq!(at(&shown, "Fjellet").0, 180);
    // Without a caption too.
    let shown = page(css, "<div class=t><div class=i></div></div>");
    assert_eq!(one(&shown, BLUE).2, 180);
}

#[test]
fn a_table_in_a_centre_has_its_words_from_the_left() {
    let css = "table { border-spacing: 0 } td { padding: 0 }";
    for (from, to) in [("<center>", "</center>"), ("<div align=center>", "</div>")] {
        let body = format!("{from}<table width=500><tr><td>v</td></tr></table>{to}");
        assert_eq!(at(&page(css, &body), "v").0, 150, "{from}");
    }
    // A heading of a column is still in the middle of it.
    let body = "<center><table width=500><tr><th>h</th></tr></table></center>";
    assert!(at(&page(css, body), "h").0 > 380);
}

#[test]
fn a_very_long_word_is_cut_only_where_it_must_be() {
    let word = "abcdefghij".repeat(20);
    let body = format!("<p>{word}</p>");
    let css = "p { margin: 0; font: 4px monospace; width: 2000px }";
    assert_eq!(
        words(&sized(css, &body, 2000).layout)
            .split_whitespace()
            .count(),
        1
    );
    // Cut anywhere, its lines are as full as they can be.
    let css = "p { margin: 0; font: 16px monospace; width: 400px; overflow-wrap: anywhere }";
    let shown = page(css, &body);
    let lines: Vec<usize> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Text { text, .. } => Some(text.len()),
            _ => None,
        })
        .collect();
    let most = *lines.iter().max().expect("lines");
    let short = lines
        .iter()
        .take(lines.len() - 1)
        .filter(|&&l| l + 2 < most)
        .count();
    assert!(lines.len() > 3 && short == 0, "{lines:?}");
    // What must not be cut and is wider than the window is still not out of sight.
    let css = "p { margin: 0; font: 16px monospace }";
    let shown = sized(css, &body, 800);
    for p in &shown.layout.paints {
        if let Paint::Text { x, width, .. } = p {
            assert!(x + width <= 800, "{x} {width}");
        }
    }
}

#[test]
fn a_name_that_counts_more_wins() {
    let css = "html { --a: #fe0000 !important } :root { --a: #0000fe } p { height: 5px; background: var(--a) }";
    assert_eq!(boxes(&page(css, "<p></p>"), RED).len(), 1);
}

#[test]
fn styles_reach_to_the_end_of_a_long_page() {
    let mut css: String = (0..500)
        .map(|n| format!(".nope{n} a {{ color: #333 }} "))
        .collect();
    css += "footer a { display: block; width: 100px; height: 100px; background: #fe0000 }";
    let mut body =
        "<div>".repeat(12) + &"<p><a href=#>x</a></p>".repeat(800) + &"</div>".repeat(12);
    body += "<footer><a href=#>SIST</a></footer>";
    assert_eq!(boxes(&page(&css, &body), RED).len(), 1);
}

#[test]
fn rules_that_ask_of_what_is_around_still_fit() {
    let css = "#a .b p, section > .c ~ .d em, .e + .f b { color: #fe0000 }";
    let body = "<div id=a><div class=b><div><p>en</p></div></div></div>\
                <section><i class=c></i><span class=d><em>to</em></span></section>\
                <i class=e></i><i class=f><b>tre</b></i>";
    let shown = page(css, body);
    let red = shown
        .layout
        .paints
        .iter()
        .filter(|p| matches!(p, Paint::Text { color, .. } if color.r == 0xfe));
    assert_eq!(red.count(), 3);
}

#[test]
fn a_button_is_as_wide_as_it_says_with_its_edges() {
    let css = "button { width: 100%; padding: 8px 12px; border: 1px solid; background: #0000fe }";
    assert_eq!(one(&page(css, "<button>Logg inn</button>"), BLUE).2, 800);
}

#[test]
fn long_tables_are_shown_to_their_end() {
    let rows: String = (0..10_000)
        .map(|n| format!("<tr><td>rad {n}</td></tr>"))
        .collect();
    let shown = page("", &format!("<table>{rows}</table>"));
    assert!(words(&shown.layout).contains("rad 9999"));
}

fn pictured(css: &str, body: &str, pictures: &Pictures) -> Shown {
    let mut sheets = Sheets::default();
    sheets.add("body { margin: 0 }");
    sheets.add(css);
    let html = format!("<!doctype html><html><body>{body}</body></html>");
    let fonts = Rc::default();
    show_with(
        &parse_page(&html).root,
        &sheets,
        (&fonts, pictures),
        800,
        600,
    )
}

fn picture_of(w: i32, h: i32) -> Pix {
    Pix {
        w,
        h,
        wide: w,
        px: vec![0xff00_ff00; (w * h) as usize],
    }
}

/// Where the pictures of the page are painted.
fn places(shown: &Shown) -> Vec<(i32, i32, i32, i32)> {
    let each = shown.layout.paints.iter().filter_map(|p| match p {
        Paint::Picture { rect, .. } => Some((rect.x, rect.y, rect.w, rect.h)),
        _ => None,
    });
    each.collect()
}

#[test]
fn pictures_are_as_large_as_they_are_unless_the_page_says_otherwise() {
    let pictures = Pictures::default();
    pictures.take("a.png", Some(picture_of(40, 20)));
    let of = |css: &str, body: &str| places(&pictured(css, body, &pictures));
    assert_eq!(of("", "<img src=a.png>"), [(0, 0, 40, 20)]);
    assert_eq!(of("", "<img src=a.png width=80>"), [(0, 0, 80, 40)]);
    assert_eq!(
        of("img { height: 10px }", "<img src=a.png>"),
        [(0, 6, 20, 10)]
    );
    assert_eq!(
        of("", "<img src=a.png width=10 height=30>"),
        [(0, 0, 10, 30)]
    );
    let css = "div { width: 20px } img { max-width: 100%; height: auto }";
    assert_eq!(of(css, "<div><img src=a.png></div>"), [(0, 6, 20, 10)]);
    let css = "img { border: 2px solid; padding: 3px }";
    assert_eq!(of(css, "<img src=a.png>"), [(5, 5, 40, 20)]);
    // Side by side in a line, and a block of its own when the page says.
    assert_eq!(of("", "<img src=a.png><img src=a.png>").len(), 2);
    let css = "img { display: block; margin: 0 auto }";
    assert_eq!(of(css, "<img src=a.png>"), [(380, 0, 40, 20)]);
    assert!(of("img { display: none }", "<img src=a.png>").is_empty());
    // Where the address is kept for a script to put in.
    assert_eq!(of("", "<img data-src=a.png src='data:x'>").len(), 1);
    assert_eq!(of("", "<img srcset='a.png 1x, b.png 2x'>").len(), 1);
}

#[test]
fn a_picture_is_asked_for_once_and_its_name_stands_when_it_does_not_come() {
    let pictures = Pictures::default();
    let body = "<img src=a.png alt=Fjell><img src=a.png><img src=b.png alt=Tre>";
    let shown = pictured("", body, &pictures);
    let said = words(&shown.layout);
    assert!(!said.contains("Fjell") && !said.contains("Tre") && places(&shown).is_empty());
    let mut wanted = [pictures.wants(), pictures.wants(), pictures.wants()];
    wanted.sort();
    assert_eq!(wanted, [None, Some("a.png".into()), Some("b.png".into())]);
    assert!(pictures.take("a.png", Some(picture_of(4, 4))));
    assert!(!pictures.take("b.png", None));
    let shown = pictured("", body, &pictures);
    let said = words(&shown.layout);
    assert!(!said.contains("Fjell") && said.contains("Tre"));
    assert_eq!(places(&shown).len(), 2);
    assert!(pictures.wants().is_none());
    // No more than there is room for.
    let pictures = Pictures::default();
    assert!(!pictures.take("a.png", Some(picture_of(6000, 5000))));
    assert!(pictures.take("b.png", Some(picture_of(5000, 4000))));
    assert!(!pictures.take("c.png", Some(picture_of(4000, 2000))));
    let many: String = (0..1200).map(|n| format!("<img src={n}.png>")).collect();
    let pictures = Pictures::default();
    pictured("", &many, &pictures);
    assert_eq!(
        core::iter::from_fn(|| pictures.wants()).count(),
        super::pictures::MOST
    );
}

#[test]
fn pictures_are_stretched_and_seen_through_on_the_paper() {
    let pictures = Pictures::default();
    let mut two = picture_of(2, 1);
    two.px = vec![0xffff_0000, 0x8000_0080];
    pictures.take("a.png", Some(two));
    let shown = pictured("", "<img src=a.png width=40 height=10>", &pictures);
    let (w, h) = (60u32, 20u32);
    let mut px = vec![0u32; (w * h) as usize];
    let mut canvas = zelqa_gfx::Canvas::new(&mut px, w, h).expect("a canvas");
    let palette = zelqa_design::Appearance::Light.palette();
    let whole = PxRect::new(0, 0, w as i32, h as i32);
    let white = Color::rgb(255, 255, 255);
    crate::render::paint_at(
        &mut canvas,
        &shown.layout,
        palette,
        white,
        ((0, 0), 1),
        whole,
        |_| None,
    );
    let at = |x: u32, y: u32| px[(y * w + x) as usize] & 0x00ff_ffff;
    assert_eq!(at(5, 7), 0xff0000);
    let through = at(35, 7);
    let (r, b) = (through >> 16 & 255, through & 255);
    assert!((125..=129).contains(&r) && b > 250, "{through:06x}");
    assert_eq!((at(45, 7), at(5, 17)), (0xffffff, 0xffffff));
}

#[test]
fn pictures_keep_to_the_round_corners_of_their_box() {
    let pictures = Pictures::default();
    pictures.take("a.png", Some(picture_of(40, 40)));
    let css = "img { display: block; border-radius: 20px }";
    let shown = pictured(css, "<img src=a.png>", &pictures);
    let paint = |p: &Paint| matches!(p, Paint::Picture { .. });
    let at = shown
        .layout
        .paints
        .iter()
        .position(paint)
        .expect("a picture");
    let cut = shown.layout.paints[..at]
        .iter()
        .rev()
        .find_map(|p| match p {
            Paint::Cut(cut) => *cut,
            _ => None,
        });
    let round = cut.and_then(|c| c.round).expect("cut round");
    assert_eq!(round.1.most(), 20);
}

#[test]
fn pictures_held_to_their_room_do_not_widen_it() {
    let pictures = Pictures::default();
    pictures.take("l.png", Some(picture_of(1600, 800)));
    let held = "img { max-width: 100%; height: auto; display: block } ";
    let widths = |css: &str, body: &str| {
        let shown = pictured(&(held.to_string() + css), body, &pictures);
        places(&shown).iter().map(|p| p.2).collect::<Vec<_>>()
    };
    let three = "<div class=g><img src=l.png><img src=l.png><img src=l.png></div>";
    let css = ".g { display: grid; grid-template-columns: 1fr 1fr 1fr }";
    assert_eq!(widths(css, three), [267, 266, 267]);
    let css = ".g { display: flex } .g div { flex: 1 }";
    let two = "<div class=g><div><img src=l.png></div><div><img src=l.png></div></div>";
    assert_eq!(widths(css, two), [400, 400]);
    let css = "table { border-spacing: 0 } td { padding: 0 }";
    let table = "<table><tr><td><img src=l.png></td><td>kort tekst</td></tr></table>";
    let got = widths(css, table);
    assert!(got[0] > 600 && got[0] < 780, "{got:?}");
}

#[test]
fn pictures_keep_their_shape_when_held_in() {
    let pictures = Pictures::default();
    pictures.take("a.png", Some(picture_of(400, 200)));
    let of = |css: &str| places(&pictured(css, "<img src=a.png>", &pictures))[0];
    let got = of("img { max-height: 100px; display: block }");
    assert_eq!((got.2, got.3), (200, 100));
    let css = "* { box-sizing: border-box } img { display: block; width: 430px; height: auto; padding: 10px; border: 5px solid }";
    let got = of(css);
    assert_eq!((got.2, got.3), (400, 200));
    // Filling a box of another shape, or whole inside it.
    let css = "img { display: block; width: 100px; height: 100px; object-fit: cover }";
    assert_eq!(of(css), (-50, 0, 200, 100));
    let css = "img { display: block; width: 100px; height: 100px; object-fit: contain }";
    assert_eq!(of(css), (0, 25, 100, 50));
    // What is larger than the box is not seen outside it.
    let css = "img { display: block; width: 100px; height: 100px; object-fit: cover }";
    let shown = pictured(css, "<img src=a.png>", &pictures);
    let paint = |p: &Paint| matches!(p, Paint::Picture { .. });
    let at = shown
        .layout
        .paints
        .iter()
        .position(paint)
        .expect("a picture");
    let cut = shown.layout.paints[..at]
        .iter()
        .rev()
        .find_map(|p| match p {
            Paint::Cut(cut) => *cut,
            _ => None,
        });
    let cut = cut.expect("cut").rect;
    assert_eq!((cut.x, cut.w), (0, 100));
}

#[test]
fn pictures_in_rows_keep_their_width_and_in_columns_fill_it() {
    let pictures = Pictures::default();
    pictures.take("v.png", Some(picture_of(48, 48)));
    pictures.take("b.png", Some(picture_of(1200, 800)));
    pictures.take("a.png", Some(picture_of(40, 20)));
    let long = "et langt avsnitt som går over mange linjer ".repeat(12);
    let beside = |css: &str, img: &str| {
        let body = format!("<div class=m><img src={img}><div><p>{long}</p></div></div>");
        places(&pictured(
            &format!(".m {{ display: flex; gap: 12px }} {css}"),
            &body,
            &pictures,
        ))[0]
    };
    assert_eq!(beside("", "v.png").2, 48);
    let got = beside(
        "img { width: 48px; height: 48px } .m { align-items: center }",
        "v.png",
    );
    assert_eq!((got.2, got.3), (48, 48));
    let got = beside(
        "img { width: 200px; height: auto; align-self: flex-start }",
        "b.png",
    );
    assert_eq!((got.2, got.3), (200, 133));
    let got = beside(
        "img { width: 40%; height: auto; align-self: flex-start }",
        "b.png",
    );
    assert_eq!((got.2, got.3), (320, 213));
    let got = beside(
        "img { max-width: 100%; height: auto; align-self: flex-start }",
        "b.png",
    );
    assert_eq!((got.2, got.3), (800, 533));
    let got = places(&pictured(
        ".r { display: flex; height: 100px }",
        "<div class=r><img src=a.png></div>",
        &pictures,
    ))[0];
    assert_eq!((got.2, got.3), (200, 100));
    let column = ".c { display: flex; flex-direction: column; width: 300px }";
    let got = places(&pictured(
        column,
        "<div class=c><img src=a.png></div>",
        &pictures,
    ))[0];
    assert_eq!((got.2, got.3), (300, 150));
    let grid = ".g { display: grid; width: 300px }";
    let got = places(&pictured(
        grid,
        "<div class=g><img src=a.png></div>",
        &pictures,
    ))[0];
    assert_eq!((got.2, got.3), (40, 20));
}

#[test]
fn a_picture_made_larger_is_smooth() {
    let pictures = Pictures::default();
    let mut two = picture_of(2, 1);
    two.px = vec![0xff00_0000, 0xffff_ffff];
    pictures.take("a.png", Some(two));
    let shown = pictured("", "<img src=a.png width=40 height=10>", &pictures);
    let (w, h) = (40u32, 20u32);
    let mut px = vec![0u32; (w * h) as usize];
    let mut canvas = zelqa_gfx::Canvas::new(&mut px, w, h).expect("a canvas");
    let palette = zelqa_design::Appearance::Light.palette();
    let whole = PxRect::new(0, 0, w as i32, h as i32);
    let white = Color::rgb(255, 255, 255);
    crate::render::paint_at(
        &mut canvas,
        &shown.layout,
        palette,
        white,
        ((0, 0), 1),
        whole,
        |_| None,
    );
    let greys: Vec<u32> = (0..w).map(|x| px[(10 * w + x) as usize] & 255).collect();
    assert!(greys.windows(2).all(|p| p[0] <= p[1]), "{greys:?}");
    assert_eq!((greys[0], greys[39]), (0, 255));
    assert!(
        greys.iter().filter(|g| (30..225).contains(*g)).count() > 10,
        "{greys:?}"
    );
}

#[test]
fn pictures_with_a_height_in_percent_are_shown() {
    let pictures = Pictures::default();
    pictures.take("l.png", Some(picture_of(240, 60)));
    pictures.take("s.png", Some(picture_of(40, 20)));
    let size = |css: &str, body: &str| {
        let got = places(&pictured(css, body, &pictures))[0];
        (got.2, got.3)
    };
    let h = ".h { height: 60px } img { height: 100% }";
    assert_eq!(size(h, "<div class=h><img src=l.png></div>"), (240, 60));
    assert_eq!(
        size(h, "<div class=h><a href=x><img src=l.png></a></div>"),
        (240, 60)
    );
    let h = ".h { height: 30px } img { height: 100% }";
    assert_eq!(size(h, "<div class=h><img src=l.png></div>"), (120, 30));
    let h = "header { display: flex; height: 60px } img { height: 100% }";
    assert_eq!(size(h, "<header><img src=l.png></header>"), (240, 60));
    let h = "header { display: flex; align-items: center; height: 64px; padding: 8px } img { height: 50% }";
    assert_eq!(size(h, "<header><img src=l.png></header>"), (128, 32));
    let h = "img { height: 100% }";
    assert_eq!(size(h, "<div><img src=s.png></div>"), (40, 20));
    let h = ".h { height: 30px } img { display: block; height: 100% }";
    assert_eq!(size(h, "<div class=h><img src=l.png></div>"), (120, 30));
}

#[test]
fn a_picture_that_does_not_come_keeps_the_room_the_page_gave_it() {
    let pictures = Pictures::default();
    pictures.take("no.png", None);
    let css = "img { display: block; max-width: 100%; height: auto } p { margin: 0 }";
    let body = "<div style='width:300px'><img src=no.png width=600 height=400 alt='A mountain'></div><p>after</p>";
    let shown = pictured(css, body, &pictures);
    assert!(at(&shown, "after").1 > 200, "{:?}", at(&shown, "after"));
    let css = "img { width: 40px; height: 40px } .r { display: flex } p { margin: 0 }";
    let body = "<div class=r><img src=no.png alt='Ola Nordmann Hansen'></div><p>under</p>";
    let shown = pictured(css, body, &pictures);
    assert!(at(&shown, "under").1 <= 60);
    let cut = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Cut(Some(cut)) => Some(cut.rect),
        _ => None,
    });
    let cut = cut.expect("cut");
    assert_eq!((cut.w, cut.h), (40, 40));
}

#[test]
fn a_picture_put_in_later_is_shown_once_and_addresses_may_hold_commas() {
    let pictures = Pictures::default();
    pictures.take("a.png", Some(picture_of(4, 4)));
    let lazy = "<div><img data-src=a.png><noscript><img src=a.png></noscript></div>";
    assert_eq!(places(&pictured("", lazy, &pictures)).len(), 1);
    assert_eq!(
        places(&pictured("", "<img data-src=a.png>", &pictures)).len(),
        1
    );
    let fresh = Pictures::default();
    pictured(
        "",
        "<img srcset='http://c/w_300,h_200/a.png 1x, b.png 2x'>",
        &fresh,
    );
    assert_eq!(fresh.wants().as_deref(), Some("http://c/w_300,h_200/a.png"));
}

#[test]
fn a_shrunk_picture_is_the_mean_of_what_it_stands_for() {
    // Stripes across and stripes down: each way the mean is taken.
    for across in [false, true] {
        half_grey(across);
    }
}

fn half_grey(across: bool) {
    let pictures = Pictures::default();
    let mut checks = picture_of(40, 4);
    for (n, px) in checks.px.iter_mut().enumerate() {
        let (x, y) = (n % 40, n / 40);
        *px = if (if across { x } else { y }) % 2 == 0 {
            0xff00_0000
        } else {
            0xffff_ffff
        };
    }
    pictures.take("a.png", Some(checks));
    let shown = pictured(
        "img { display: block }",
        "<img src=a.png width=10 height=1>",
        &pictures,
    );
    let mut px = vec![0u32; 100];
    let mut canvas = zelqa_gfx::Canvas::new(&mut px, 10, 10).expect("a canvas");
    let palette = zelqa_design::Appearance::Light.palette();
    let white = Color::rgb(255, 255, 255);
    let whole = PxRect::new(0, 0, 10, 10);
    crate::render::paint_at(
        &mut canvas,
        &shown.layout,
        palette,
        white,
        ((0, 0), 1),
        whole,
        |_| None,
    );
    for (x, px) in px.iter().take(10).enumerate() {
        let grey = px & 255;
        assert!((100..=156).contains(&grey), "{across} {x}: {grey}");
    }
}

/// How much of the picture of a page `w` by `h` is of each colour.
fn drawn(css: &str, body: &str, (w, h): (u32, u32)) -> Vec<u32> {
    let shown = sized(css, body, w as i32);
    let mut px = vec![0x00ff_ffffu32; (w * h) as usize];
    let mut canvas = zelqa_gfx::Canvas::new(&mut px, w, h).expect("a canvas");
    let palette = zelqa_design::Appearance::Light.palette();
    let white = Color::rgb(255, 255, 255);
    let whole = PxRect::new(0, 0, w as i32, h as i32);
    crate::render::paint_at(
        &mut canvas,
        &shown.layout,
        palette,
        white,
        ((0, 0), 1),
        whole,
        |_| None,
    );
    px.iter().map(|p| p & 0x00ff_ffff).collect()
}

fn count(px: &[u32], colour: u32) -> usize {
    px.iter().filter(|&&p| p == colour).count()
}

#[test]
fn drawings_are_drawn_with_the_colours_of_the_page() {
    let css =
        "svg { display: block } .a { fill: #00f } :root { --b: #0f0 } g .c { fill: var(--b) }";
    let body = "<svg width=40 height=40 viewBox='0 0 40 40'><rect x=0 y=0 width=10 height=10 class=a />\
        <g><rect x=10 width=10 height=10 class=c></rect></g>\
        <rect x=20 width=10 height=10 fill=currentColor></rect>\
        <rect x=31 width=8 height=10 fill=none stroke='#f00' stroke-width=2 /></svg>";
    let px = drawn(
        &(css.to_string() + " body { color: #123456 }"),
        body,
        (40, 40),
    );
    assert_eq!(count(&px, 0x0000ff), 100);
    assert_eq!(count(&px, 0x00ff00), 100);
    assert_eq!(count(&px, 0x123456), 100);
    assert!(count(&px, 0xff0000) >= 60, "{}", count(&px, 0xff0000));
}

#[test]
fn a_drawing_is_stretched_by_its_box_and_a_shape_is_used_by_name() {
    let sprite = "<svg style='display:none'><defs><symbol id=s viewBox='0 0 2 2'><rect width=2 height=2 /></symbol></defs></svg>";
    let body = format!(
        "{sprite}<svg viewBox='0 0 10 10' style='display:block;width:20px;fill:#00f'><use href=#s width=5 height=5 /></svg>"
    );
    let px = drawn("", &body, (20, 20));
    assert_eq!(count(&px, 0x0000ff), 100);
    let body = "<svg viewBox='0 0 10 20' width=40 height=40 style='display:block'><rect width=10 height=20 fill='#00f'/></svg>";
    let px = drawn("", body, (40, 40));
    // Kept in its shape and in the middle.
    assert_eq!(count(&px, 0x0000ff), 20 * 40);
    assert_eq!(px[0], 0xffffff);
    let gradient = "<svg width=40 height=10 style='display:block'><defs><linearGradient id=g>\
        <stop offset=0 stop-color='#000'/><stop offset=1 stop-color='#fff'/></linearGradient></defs>\
        <rect width=40 height=10 fill='url(#g)'/></svg>";
    let px = drawn("", gradient, (40, 10));
    let row: Vec<u32> = (0..40).map(|x| px[200 + x] & 255).collect();
    assert!(
        row.windows(2).all(|p| p[0] <= p[1]) && row[0] < 10 && row[39] > 245,
        "{row:?}"
    );
}

#[test]
fn a_drawing_of_no_size_fills_a_block_and_takes_nothing_in_a_row() {
    let body = "<div style='width:200px'><svg viewBox='0 0 10 5'><rect width=10 height=5 fill='#00f'/></svg></div>";
    assert_eq!(count(&drawn("", body, (200, 120)), 0x0000ff), 200 * 100);
    let body = "<a style='display:inline-flex' href=/><svg viewBox='0 0 10 5'><rect width=10 height=5 fill='#00f'/></svg><span>Tindr</span></a>";
    assert_eq!(count(&drawn("", body, (200, 60)), 0x0000ff), 0);
    let body = "<p><svg width=20 height=20><circle cx=10 cy=10 r=10 /></svg> ord</p>";
    assert!(count(&drawn("p { margin: 0 }", body, (100, 40)), 0x000000) > 200);
}

#[test]
fn icons_from_a_set_fill_their_box_whatever_size_it_has() {
    let set = "<svg style='display:none'><symbol id=i viewBox='0 0 24 24'><rect width=24 height=24 /></symbol></svg>";
    for size in ["16", "48"] {
        let body = format!(
            "{set}<svg width={size} height={size} style='display:block;fill:#00f'><use href=#i /></svg>"
        );
        let n: usize = size.parse().expect("a number");
        assert_eq!(
            count(&drawn("", &body, (60, 60)), 0x0000ff),
            n * n,
            "{size}"
        );
    }
}

#[test]
fn a_size_in_letters_follows_them() {
    let body = "<p style='font-size:30px;margin:0'><svg width=1em height=1em viewBox='0 0 4 4' style='display:block;fill:#00f'><rect width=4 height=4 /></svg></p>";
    assert_eq!(count(&drawn("", body, (60, 60)), 0x0000ff), 900);
    let body = "<p style='font-size:20px;margin:0'><svg width=2rem height=2rem viewBox='0 0 4 4' style='display:block'><path d='M0 2H4' stroke='#00f' stroke-width='0.25em' style='stroke-width:0.25em' /></svg></p>";
    assert!(count(&drawn("", body, (60, 60)), 0x0000ff) > 100);
}

#[test]
fn shares_in_a_drawing_are_of_its_own_measure() {
    let body = "<svg width=60 height=40 style='display:block'><line y1=50% y2=50% x2=100% stroke='#00f' stroke-width=2 />\
                <circle cx=50% cy=50% r=10% fill='#f00'/></svg>";
    let px = drawn("", body, (60, 40));
    assert!(count(&px, 0x0000ff) >= 90, "{}", count(&px, 0x0000ff));
    assert!(count(&px, 0xff0000) > 30);
    let body = "<svg width=40 height=10 style='display:block'><defs><linearGradient id=g gradientUnits=userSpaceOnUse x2=100%>\
                <stop offset=0 stop-color='#000'/><stop offset=1 stop-color='#fff'/></linearGradient></defs>\
                <rect width=40 height=10 fill='url(#g)'/></svg>";
    let px = drawn("", body, (40, 10));
    assert!(px[0] & 255 < 10 && px[39] & 255 > 245);
}

#[test]
fn a_drawing_inside_another_has_its_own_measure() {
    let body = "<svg width=10 height=10 style='display:block'><svg x=2 y=2 width=6 height=6 viewBox='0 0 100 100'><rect width=100 height=100 fill='#00f'/></svg></svg>";
    assert_eq!(count(&drawn("", body, (10, 10)), 0x0000ff), 36);
    let body = "<svg width=10 height=10 style='display:block'><switch><rect width=5 height=5 fill='#00f'/><rect width=10 height=10 fill='#f00'/></switch></svg>";
    let px = drawn("", body, (10, 10));
    assert_eq!((count(&px, 0x0000ff), count(&px, 0xff0000)), (25, 0));
    let body = "<svg width=10 height=10 style='display:block' opacity=.5><g opacity=.5><rect width=10 height=10 fill='#000'/></g></svg>";
    let px = drawn("", body, (10, 10));
    assert!(px[0] & 255 > 185 && px[0] & 255 < 197, "{:06x}", px[0]);
}

#[test]
fn a_long_outline_is_drawn_and_too_much_work_is_given_up() {
    let d: String = (0..3000)
        .map(|n| format!("M{} 0h1v1h-1z", n % 40))
        .collect();
    assert!(d.len() > 20_000);
    let body =
        format!("<svg width=40 height=1 style='display:block'><path d='{d}' fill='#00f'/></svg>");
    let shown = sized("", &body, 120);
    std::println!(
        "{} {:?}",
        shown.layout.pictures.len(),
        shown
            .layout
            .pictures
            .iter()
            .map(|p| (p.w, p.h, p.px.iter().filter(|v| *v >> 24 != 0).count()))
            .collect::<Vec<_>>()
    );
    assert!(
        shown
            .layout
            .pictures
            .iter()
            .any(|p| p.px.iter().any(|v| v >> 24 != 0))
    );
    let many = "<rect width=1600 height=1600 fill='#00000010'/>".repeat(2000);
    let body = format!("<svg width=1600 height=1600 style='display:block'>{many}</svg>");
    let start = Instant::now();
    drawn("", &body, (1600, 40));
    let limit = if cfg!(debug_assertions) { 30 } else { 3 };
    assert!(start.elapsed().as_secs() < limit, "{:?}", start.elapsed());
}

#[test]
fn pictures_written_in_the_page_may_be_long_and_a_long_word_of_a_tag_empties_nothing() {
    let long = "A".repeat(100_000);
    let body = format!("<img src='data:image/png;base64,{long}'><p title='{long}'>her</p>");
    let parsed = crate::html::parse_page(&body);
    let mut all = Vec::new();
    parsed.root.walk(&mut all);
    let src = all
        .iter()
        .find(|e| e.tag == "img")
        .and_then(|e| e.attr("src"));
    assert_eq!(src.map(str::len), Some(100_022));
    assert!(words(&page("", &body).layout).contains("her"));
}

#[test]
fn drawings_without_a_shape_take_the_measure_of_their_box() {
    let css = "svg.a { width: 40px; height: 40px; display: block; fill: #00f }";
    let body = "<svg style='display:none'><symbol id=s viewBox='0 0 2 2'><rect width=2 height=2 /></symbol></svg><svg class=a><use href=#s /></svg>";
    assert_eq!(count(&drawn(css, body, (60, 60)), 0x0000ff), 1600);
    let body = "<svg style='display:block;width:200px;height:100px'><rect x=50% y=50% width=2% height=4% fill='#00f'/></svg>";
    let px = drawn("", body, (200, 100));
    assert_eq!(px[50 * 200 + 100], 0x0000ff);
    assert_eq!(count(&px, 0x0000ff), 16);
}

#[test]
fn a_dashed_circle_goes_round_without_a_seam_and_offsets_move_dashes() {
    let body = "<svg viewBox='0 0 40 40' width=200 height=200 style='display:block'>\
                <circle cx=20 cy=20 r=15 fill=none stroke='#000' stroke-width=4 stroke-dasharray='70 30' stroke-dashoffset=25 /></svg>";
    let px = drawn("", body, (200, 200));
    // At three o'clock, where the circle begins: within a dash that goes over it.
    for y in 96..104 {
        for x in 180..184 {
            assert_eq!(px[y * 200 + x] & 255, 0, "{x} {y}");
        }
    }
    let line = |offset: u32| {
        let body = format!(
            "<svg width=40 height=4 style='display:block'><line x1=0 y1=2 x2=40 y2=2 stroke='#000' stroke-width=4 stroke-dasharray='10' stroke-dashoffset={offset} /></svg>"
        );
        drawn("", &body, (40, 4))
    };
    let (plain, moved) = (line(0), line(10));
    assert_eq!((plain[80 + 5], moved[80 + 5]), (0x000000, 0xffffff));
}

#[test]
fn a_gradient_may_count_in_the_drawings_own_measure() {
    let of = |units: &str| {
        let body = format!(
            "<svg width=40 height=10 style='display:block'><defs><linearGradient id=g x2=20 {units}>\
            <stop offset=0 stop-color='#000'/><stop offset=1 stop-color='#fff'/></linearGradient></defs>\
            <rect width=40 height=10 fill='url(#g)'/></svg>"
        );
        drawn("", &body, (40, 10))[30] & 255
    };
    assert_eq!(of("gradientUnits=userSpaceOnUse"), 255);
    assert!(of("") < 100);
}

#[test]
fn the_outlines_of_a_page_are_held_once_and_have_an_end() {
    let d = "L9 9L0 9".repeat(5000);
    let uses = "<use href=#p />".repeat(2000);
    let body = format!(
        "<svg width=9 height=9 style='display:block'><defs><path id=p d='M0 0{d}'/></defs>{uses}</svg>"
    );
    let start = Instant::now();
    drawn("", &body.repeat(3), (20, 40));
    let limit = if cfg!(debug_assertions) { 60 } else { 6 };
    assert!(start.elapsed().as_secs() < limit, "{:?}", start.elapsed());
    // Past what a page may hold, a drawing is left empty.
    let long = "H9V9H0V0".repeat(3000);
    let last = format!(
        "<svg width=9 height=9 style='display:block'><path d='M0 0{long}' fill='#00f'/></svg>"
    );
    assert_eq!(count(&drawn("", &last, (20, 40)), 0x0000ff), 81);
    assert_eq!(count(&drawn("", &(body + &last), (20, 40)), 0x0000ff), 0);
}

#[test]
fn hidden_parts_and_colours_said_by_the_element_are_heeded() {
    let body = "<svg width=30 height=10 color='#00f' style='display:block'>\
        <rect width=10 height=10 fill=currentColor />\
        <rect x=10 width=10 height=10 fill='#f00' display=none />\
        <g visibility=hidden><rect x=20 width=10 height=10 fill='#f00' /></g></svg>";
    let px = drawn("", body, (30, 10));
    assert_eq!((count(&px, 0x0000ff), count(&px, 0xff0000)), (100, 0));
}

#[test]
fn shares_of_a_drawing_without_a_view_box_are_of_the_box_it_is_shown_in() {
    let body = "<div style='width:100px'><svg width='100%' height=10 style='display:block'><rect width=50% height=10 fill='#00f'/></svg></div>";
    assert_eq!(count(&drawn("", body, (300, 10)), 0x0000ff), 500);
    let body = "<p style='font-size:10px;margin:0'><svg width=40 height=30 style='display:block'><rect width=3em height=2em fill='#00f'/></svg></p>";
    assert_eq!(count(&drawn("", body, (40, 30)), 0x0000ff), 600);
}

#[test]
fn a_used_shape_is_placed_and_a_sliced_drawing_covers_its_box() {
    let body = "<svg width=10 height=10 style='display:block'><defs><rect id=r width=2 height=2 fill='#00f'/></defs><use href=#r x=4 y=6 /></svg>";
    let px = drawn("", body, (10, 10));
    assert_eq!(px[6 * 10 + 4], 0x0000ff);
    assert_eq!(count(&px, 0x0000ff), 4);
    let body = "<svg viewBox='0 0 20 10' width=10 height=10 preserveAspectRatio='xMinYMin slice' style='display:block'><rect width=10 height=10 fill='#00f'/></svg>";
    assert_eq!(count(&drawn("", body, (10, 10)), 0x0000ff), 100);
}

#[test]
fn a_ring_is_as_long_as_it_says_and_gradients_take_their_direction_from_others() {
    let ring = |length: &str| {
        let body = format!(
            "<svg width=40 height=40 style='display:block'><circle cx=20 cy=20 r=15 fill=none stroke='#000' stroke-width=4 {length} stroke-dasharray='75 100'/></svg>"
        );
        drawn("", &body, (40, 40))
            .iter()
            .filter(|&&p| p & 255 < 128)
            .count()
    };
    let (whole, part) = (ring("pathLength=75"), ring("pathLength=100"));
    assert!((part * 100 / whole).abs_diff(75) <= 3, "{part} of {whole}");
    let body = "<svg width=10 height=10 style='display:block'><defs><linearGradient id=a><stop offset=0 stop-color='#000'/><stop offset=1 stop-color='#fff'/></linearGradient>\
        <linearGradient id=b href=#a x2=0 y2=1></linearGradient><linearGradient id=c href=#b></linearGradient></defs><rect width=10 height=10 fill='url(#c)'/></svg>";
    let px = drawn("", body, (10, 10));
    assert!(
        (px[5] & 255) < 40 && (px[95] & 255) > 215,
        "{:06x} {:06x}",
        px[5],
        px[95]
    );
}

#[test]
fn drawing_that_costs_too_much_stops() {
    let zigzag = " L1600 1600 L0 1600 L1600 0".repeat(12_000);
    let body = format!(
        "<svg width=1600 height=1600 style='display:block'><path fill=none stroke='#f00' stroke-width=800 stroke-linejoin=round d='M0 0{zigzag}'/></svg>"
    );
    let start = Instant::now();
    drawn("", &body, (1600, 100));
    let limit = if cfg!(debug_assertions) { 40 } else { 4 };
    assert!(start.elapsed().as_secs() < limit, "{:?}", start.elapsed());
    // An ordinary large illustration is drawn to its end.
    let waves: String = (0..40)
        .map(|n| {
            format!(
                "<path d='M0 {y}Q600 {y} 1200 {y}V800H0z' fill='#{n:02x}0000'/>",
                y = 10 + n * 4
            )
        })
        .collect();
    let body = format!(
        "<svg width=1200 height=800 style='display:block'>{waves}<rect x=0 y=0 width=10 height=10 fill='#00f'/></svg>"
    );
    assert_eq!(count(&drawn("", &body, (1200, 40)), 0x0000ff), 100);
}

#[test]
fn each_limit_of_the_work_of_a_drawing_holds_by_itself() {
    let after = "<rect width=1 height=1 fill='#00f'/>";
    // Many large shapes: the work of going over them.
    let many = "<rect width=1600 height=1600 fill='#f00'/>".repeat(100);
    let body = format!(
        "<svg width=1600 height=1600 style='display:block'>{many}<rect width=10 height=10 fill='#00f'/></svg>"
    );
    assert_eq!(count(&drawn("", &body, (1600, 20)), 0x0000ff), 0);
    // A wide round stroke of many spots, though it covers hardly anything.
    let zigzag = " L1 1 L0 1".repeat(1300);
    let body = format!(
        "<svg width=1 height=1 style='display:block'><path fill=none stroke='#f00' stroke-width=800 stroke-linejoin=round d='M0 0{zigzag}'/>{after}</svg>"
    );
    assert_eq!(count(&drawn("", &body, (120, 4)), 0x0000ff), 0);
}

#[test]
fn a_drawing_of_no_size_fills_a_sized_row_around_it() {
    let circle = "<svg viewBox='0 0 24 24'><rect width=24 height=24 fill='#00f'/></svg>";
    for more in ["", "justify-content:center;align-items:center"] {
        let body =
            format!("<div style='width:48px;height:48px;display:flex;{more}'>{circle}</div>");
        assert_eq!(
            count(&drawn("", &body, (60, 60)), 0x0000ff),
            48 * 48,
            "{more}"
        );
    }
}

#[test]
fn a_line_of_dots_begins_with_one() {
    let body = "<svg width=200 height=20 style='display:block'><path d='M5 10h190' stroke='#000' stroke-width=8 stroke-linecap=round stroke-dasharray='0 20'/></svg>";
    let px = drawn("", body, (200, 20));
    assert_eq!(px[10 * 200 + 5], 0x000000);
    assert_eq!(px[10 * 200 + 185], 0x000000);
}

#[test]
fn the_colours_of_a_gradient_are_those_where_it_stands() {
    let body = "<svg width=10 height=10 color='#00f' style='display:block'><defs><linearGradient id=g><stop offset=0 stop-color=currentColor /></linearGradient></defs>\
                <g style='color:#f00'><rect width=10 height=10 fill='url(#g)'/></g></svg>";
    assert_eq!(count(&drawn("", body, (10, 10)), 0x0000ff), 100);
}

#[test]
fn a_stroke_is_as_clear_as_it_says_and_a_drawing_stands_where_it_is_told() {
    let body = "<svg width=10 height=10 style='display:block'><rect x=-5 y=-5 width=20 height=20 fill=none stroke='#000' stroke-width=20 stroke-opacity=.5 fill-opacity=1 /></svg>";
    let grey = drawn("", body, (10, 10))[0] & 255;
    assert!((126..=129).contains(&grey), "{grey}");
    for (how, at) in [
        ("xMinYMid", 0),
        ("xMidYMid", 5),
        ("xMaxYMid", 10),
        ("xMidYMin", 5),
    ] {
        let body = format!(
            "<svg viewBox='0 0 10 10' width=20 height=10 preserveAspectRatio='{how}' style='display:block'><rect width=10 height=10 fill='#00f'/></svg>"
        );
        let px = drawn("", &body, (20, 10));
        let first = (0..20).find(|&x| px[x] == 0x0000ff);
        assert_eq!(first, Some(at), "{how}");
    }
}

#[test]
fn holes_stretching_and_clear_colours_of_a_drawing() {
    let body = "<svg width=20 height=20 style='display:block'><path fill='#00f' fill-rule=evenodd d='M0 0h20v20H0zM5 5h10v10H5z'/></svg>";
    let px = drawn("", body, (20, 20));
    assert_eq!((count(&px, 0x0000ff), px[10 * 20 + 10]), (300, 0xffffff));
    let body = "<svg viewBox='0 0 10 10' width=40 height=10 preserveAspectRatio=none style='display:block'><rect width=10 height=10 fill='#00f'/></svg>";
    assert_eq!(count(&drawn("", body, (40, 10)), 0x0000ff), 400);
    let body = "<svg width=10 height=10 style='display:block'><linearGradient id=g><stop offset=0 stop-color='#000' stop-opacity=.5 /></linearGradient><rect width=10 height=10 fill='url(#g)'/></svg>";
    let grey = drawn("", body, (10, 10))[0] & 255;
    assert!((126..=129).contains(&grey), "{grey}");
}

#[test]
fn sheets_hidden_the_old_way_and_units_of_paper_are_read() {
    let body = "<svg width=20 height=10 style='display:block'><rect class=a width=10 height=10 /><rect class=b x=10 width=10 height=10 /></svg>";
    let px = drawn("<![CDATA[ .a{fill:#00f} .b{fill:#f00} ]]>", body, (20, 10));
    assert_eq!((count(&px, 0x0000ff), count(&px, 0xff0000)), (100, 100));
    let css = "<!-- .a{background:#0000fe} .b{background:#fe0000} -->";
    assert_eq!(
        boxes(&page(css, "<div class=a style='height:5px'></div>"), BLUE).len(),
        1
    );
    let body = "<svg width=40 height=20 style='display:block'><rect width=12pt height=12pt fill='#00f'/><line x1=20 y1=10 x2=40 y2=10 stroke='#f00' stroke-width=3pt /></svg>";
    let px = drawn("", body, (40, 20));
    assert_eq!((count(&px, 0x0000ff), count(&px, 0xff0000)), (256, 80));
}

#[test]
fn drawings_that_use_one_another_over_and_over_come_to_an_end() {
    let mut steps = String::from("<rect id=l0 width=9 height=9 />");
    for n in 1..29 {
        steps += &format!(
            "<g id=l{n}><use href=#l{m} /><use href=#l{m} /></g>",
            m = n - 1
        );
    }
    let one = format!("<svg width=9 height=9><defs>{steps}</defs><use href=#l28 /></svg>");
    // Past what a page may go through, a drawing is left empty.
    let last =
        "<svg width=9 height=9 style='display:block'><rect width=9 height=9 fill='#00f'/></svg>";
    let start = Instant::now();
    assert_eq!(
        count(&drawn("", &(one.repeat(20) + last), (20, 400)), 0x0000ff),
        0
    );
    let limit = if cfg!(debug_assertions) { 40 } else { 4 };
    assert!(start.elapsed().as_secs() < limit, "{:?}", start.elapsed());
    assert_eq!(count(&drawn("", last, (20, 20)), 0x0000ff), 81);
}

#[test]
fn colours_said_around_a_drawing_reach_into_it() {
    let body = "<div class=a><svg width=10 height=10 style='display:block'><rect width=10 height=10 /></svg></div>\
                <p style='margin:0;fill:#f00'><svg width=10 height=10 style='display:block'><rect width=10 height=10 /></svg></p>";
    let px = drawn(".a { fill: #00f }", body, (10, 20));
    assert_eq!((count(&px, 0x0000ff), count(&px, 0xff0000)), (100, 100));
}

#[test]
fn a_drawing_with_one_side_said_has_the_ordinary_other() {
    let body =
        "<svg width=50 style='display:block'><rect width=100% height=100% fill='#00f'/></svg>";
    assert_eq!(count(&drawn("", body, (400, 160)), 0x0000ff), 50 * 150);
    let body =
        "<svg height=40 style='display:block'><rect width=100% height=100% fill='#00f'/></svg>";
    assert_eq!(count(&drawn("", body, (400, 50)), 0x0000ff), 300 * 40);
}

#[test]
fn shares_and_letters_of_shapes_dashes_and_used_symbols() {
    let body = "<svg width=200 height=100 style='display:block'><rect width=200 height=100 rx=25% fill='#00f'/></svg>";
    let px = drawn("", body, (200, 100));
    // The ends are half ovals as high as the box, as other browsers draw them.
    assert_eq!((px[3 * 200 + 20], px[30 * 200 + 1]), (0xffffff, 0xffffff));
    assert_eq!(px[50 * 200 + 1], 0x0000ff);
    let ring = "<svg width=60 height=60 style='display:block'><circle cx=30 cy=30 r=20 fill=none stroke='#000' stroke-width=8 stroke-dasharray=25% /></svg>";
    let dark = drawn("", ring, (60, 60))
        .iter()
        .filter(|&&p| p & 255 < 128)
        .count();
    assert!((300..700).contains(&dark), "{dark}");
    let body = "<p style='font-size:16px;margin:0'><svg width=80 height=60 style='display:block'><symbol id=s viewBox='0 0 10 10'><rect width=10 height=10 fill='#00f'/></symbol><use href=#s width=2em height=2em /></svg></p>";
    assert_eq!(count(&drawn("", body, (80, 60)), 0x0000ff), 32 * 32);
}

#[test]
fn moves_are_made_in_order_and_round_their_middle_and_fills_are_as_clear_as_said() {
    let body = "<svg width=40 height=40 style='display:block'><rect width=5 height=5 fill='#00f' transform='translate(10 0) scale(2)'/></svg>";
    let px = drawn("", body, (40, 40));
    assert_eq!((px[10], px[5]), (0x0000ff, 0xffffff));
    let body = "<svg width=40 height=40 style='display:block'><g transform='translate(10 0)'><rect width=5 height=5 fill='#00f' transform='scale(2)'/></g></svg>";
    let px = drawn("", body, (40, 40));
    assert_eq!((px[10], px[19], px[5]), (0x0000ff, 0x0000ff, 0xffffff));
    let body = "<svg width=20 height=20 style='display:block'><rect width=10 height=20 fill='#00f' transform='rotate(90)' transform-origin='10 10'/></svg>";
    let px = drawn("", body, (20, 20));
    assert_eq!(count(&px, 0x0000ff), 200);
    assert_eq!(px[5 * 20 + 2], 0x0000ff);
    let body = "<svg width=10 height=10 style='display:block'><rect width=10 height=10 fill='#000' fill-opacity=.5 /></svg>";
    let grey = drawn("", body, (10, 10))[0] & 255;
    assert!((126..=129).contains(&grey), "{grey}");
    // A gradient of a shape begins at its own corner.
    let body = "<svg width=40 height=10 style='display:block'><linearGradient id=g><stop offset=0 stop-color='#000'/><stop offset=1 stop-color='#fff'/></linearGradient><rect x=20 width=20 height=10 fill='url(#g)'/></svg>";
    let px = drawn("", body, (40, 10));
    assert!(
        (px[20] & 255) < 30 && (px[39] & 255) > 225,
        "{:06x} {:06x}",
        px[20],
        px[39]
    );
    let body = "<svg width=20 height=20 style='display:block'><rect x=5 y=5 width=10 height=10 fill='#00f' stroke='#f00' stroke-width=4 paint-order=stroke /></svg>";
    let px = drawn("", body, (20, 20));
    assert_eq!(count(&px, 0x0000ff), 100);
}

#[test]
fn positioned_boxes_are_painted_in_the_order_of_the_page() {
    let body = "<div style='position:relative;height:40px'><div style='position:absolute;inset:0;background:#fe0000;z-index:0'></div>\
                <p style='position:relative;margin:0;height:10px;background:#0000fe'></p></div>";
    let px = drawn("", body, (100, 40));
    assert_eq!((px[5 * 100 + 5], px[30 * 100 + 5]), (0x0000fe, 0xfe0000));
}

#[test]
fn drawings_fade_with_what_they_stand_in_and_flat_gradients_have_their_other_colour() {
    let body = "<div style='opacity:.5'><svg width=10 height=10 style='display:block'><rect width=10 height=10 /></svg></div>";
    let grey = drawn("", body, (10, 10))[0] & 255;
    assert!((126..=129).contains(&grey), "{grey}");
    let pictures = Pictures::default();
    pictures.take("a.png", Some(picture_of(10, 10)));
    let shown = pictured(
        "",
        "<div style='opacity:.5'><img src=a.png></div>",
        &pictures,
    );
    let seen = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Picture { seen, .. } => Some(*seen),
        _ => None,
    });
    assert_eq!(seen, Some(128));
    let body = "<svg width=40 height=10 style='display:block'><linearGradient id=g><stop offset=0 stop-color='#000'/></linearGradient><line x1=0 y1=5 x2=40 y2=5 stroke='url(#g) #f00' stroke-width=4 /></svg>";
    assert_eq!(count(&drawn("", body, (40, 10)), 0xff0000), 160);
}

/// The page of `body` with what has been done to its fields.
fn typed(body: &str, do_to: impl FnOnce(&Dom<'_>, &mut Fields)) -> (Shown, Vec<u32>) {
    let html = format!("<!doctype html><html><body>{body}</body></html>");
    let root = parse_page(&html).root;
    let mut fields = Fields::default();
    do_to(&Dom::new(&root), &mut fields);
    let mut sheets = Sheets::default();
    sheets.add("body { margin: 0 }");
    let (fonts, pictures) = (Rc::default(), Pictures::default());
    let shown = show_filled(&root, &sheets, (&fonts, &pictures, &fields), 200, 100);
    let mut px = vec![0x00ff_ffffu32; 200 * 100];
    let mut canvas = zelqa_gfx::Canvas::new(&mut px, 200, 100).expect("a canvas");
    let palette = zelqa_design::Appearance::Light.palette();
    let whole = PxRect::new(0, 0, 200, 100);
    let white = Color::rgb(255, 255, 255);
    crate::render::paint_at(
        &mut canvas,
        &shown.layout,
        palette,
        white,
        ((0, 0), 1),
        whole,
        |_| None,
    );
    (shown, px)
}

/// The place in `dom` of the control called `name`.
fn called(dom: &Dom<'_>, name: &str) -> usize {
    let found = dom
        .nodes
        .iter()
        .position(|n| n.el.attr("name") == Some(name));
    found.expect(name)
}

#[test]
fn fields_are_boxes_of_their_size_which_the_page_may_style() {
    let body = "<input name=a><br><input name=b style='width:80px;height:30px;background:#0000fe;border:0'>";
    let (shown, px) = typed(body, |_, _| {});
    let rects: Vec<PxRect> = shown.layout.interactive.iter().map(|i| i.rect).collect();
    assert_eq!((rects[0].w, rects[0].h), (158, 22));
    assert_eq!((rects[1].w, rects[1].h), (84, 32));
    assert!(count(&px, 0x0000fe) > 2200);
}

#[test]
fn the_caret_stands_where_the_next_letter_goes_also_in_a_full_line() {
    let body = "<input name=a value='iiiiiiii' style='color:#fe0000;border:0;width:100px'>";
    let caret = |at: usize, text: &str| {
        let (_, px) = typed(body, |dom, fields| {
            let a = called(dom, "a");
            assert!(fields.write(dom, a, text.to_string()));
            fields.focus = Some((a, at));
        });
        // The column with most of the colour, which the stroke is all of.
        let of = |x: usize| (0..100).filter(|y| px[y * 200 + x] == 0xfe0000).count();
        (0..200).max_by_key(|&x| of(x)).filter(|&x| of(x) >= 12)
    };
    let start = caret(0, "iiiiiiii").expect("a caret");
    let end = caret(8, "iiiiiiii").expect("a caret");
    assert!(start < 8 && end > start + 10, "{start} {end}");
    let long = "a".repeat(60);
    let last = caret(60, &long).expect("a caret in a full line");
    assert!(last > 70 && last < 100, "{last}");
}

#[test]
fn what_is_sent_is_as_the_form_says() {
    let body = "<form action='/a?x=1' method=GET id=f><fieldset disabled><input name=no value=1></fieldset>\
        <input name=yes value='æ &=%'><input type=radio name=r value=1 checked><input type=radio name=r value=2>\
        <input type=checkbox name=c value=v checked><input value=nameless>\
        <select name=s><optgroup><option>a</option><option selected value=2>b</option></optgroup></select>\
        <textarea name=t>\nfirst\nsecond</textarea><button name=go value=1>Go</button>\
        <button name=other value=2 formaction=/b formmethod=post>Other</button></form>\
        <input name=outside form=f value=o><input name=lost value=l>";
    let root = parse_page(&format!("<!doctype html><html><body>{body}</body></html>")).root;
    let dom = Dom::new(&root);
    let fields = Fields::default();
    let sent = fields.send(&dom, called(&dom, "yes")).expect("sent");
    assert_eq!((sent.action.as_str(), sent.post), ("/a?x=1", false));
    assert_eq!(
        sent.body,
        "yes=%C3%A6+%26%3D%25&r=1&c=v&s=2&t=first%0D%0Asecond&go=1&outside=o"
    );
    let other = fields.send(&dom, called(&dom, "other")).expect("sent");
    assert_eq!((other.action.as_str(), other.post), ("/b", true));
    assert!(other.body.contains("other=2") && !other.body.contains("go="));
    assert_eq!(fields.send(&dom, called(&dom, "lost")), None);
}

fn dom_of(body: &str) -> crate::html::Document {
    parse_page(&format!("<!doctype html><html><body>{body}</body></html>"))
}

#[test]
fn choices_that_cannot_be_taken_are_not_and_several_are_all_sent() {
    let page = dom_of(
        "<form><select name=a><option disabled value=x>x</option><optgroup disabled><option value=y>y</option>\
         </optgroup><option value=b>b</option></select>\
         <select name=m multiple><option>1</option></select>\
         <select name=n multiple><option selected>2</option><option>3</option><option selected>4</option></select>\
         <input type=radio name=r value=1 checked><input type=radio name=r value=2 checked></form>",
    );
    let dom = Dom::new(&page.root);
    let mut fields = Fields::default();
    let (a, first) = (called(&dom, "a"), called(&dom, "r"));
    assert_eq!(fields.send(&dom, a).unwrap().body, "a=b&n=2&n=4&r=2");
    assert!(!fields.is_ticked(&dom, first));
    for steps in [1, 1, -1] {
        fields.step(&dom, a, steps);
        assert!(fields.send(&dom, a).unwrap().body.starts_with("a=b&"));
    }
}

#[test]
fn a_button_that_cannot_be_used_sends_nothing_and_a_dialog_form_goes_nowhere() {
    let page = dom_of(
        "<form action=/a><input name=q><button disabled formaction=https://evil.example/x>go</button></form>\
         <form method=dialog><input name=d><button>ok</button></form>",
    );
    let dom = Dom::new(&page.root);
    let fields = Fields::default();
    assert_eq!(fields.send(&dom, called(&dom, "q")), None);
    assert_eq!(fields.send(&dom, called(&dom, "d")), None);
}

#[test]
fn fields_that_cannot_be_used_cannot_be_pressed() {
    let body = "<input disabled><textarea disabled></textarea><fieldset disabled><input type=checkbox>\
                <button>b</button></fieldset><label>Navn <input disabled></label>";
    let (shown, _) = typed(body, |_, _| {});
    assert!(shown.layout.interactive.is_empty());
}

#[test]
fn long_values_are_kept_written_over_and_bounded() {
    let long = "v".repeat(40_000);
    let page = dom_of(&format!(
        "<form><input type=hidden name=v value='{long}'><textarea name=t>{long}</textarea></form>"
    ));
    let dom = Dom::new(&page.root);
    let mut fields = Fields::default();
    let (v, t) = (called(&dom, "v"), called(&dom, "t"));
    let body = fields.send(&dom, v).unwrap().body;
    assert_eq!(body.len(), 2 * 40_000 + 5);
    assert!(fields.write(&dom, t, long[1..].to_string()));
    assert!(!fields.write(&dom, t, "a".repeat(fields::MOST_WRITTEN + 1)));
    assert_eq!(fields.text(&dom, t).len(), 39_999);
    let big = "æ".repeat(fields::MOST_WRITTEN / 2);
    let many: String = (0..9)
        .map(|n| format!("<textarea name=t{n}></textarea>"))
        .collect();
    let page = dom_of(&format!("<form>{many}</form>"));
    let dom = Dom::new(&page.root);
    let mut fields = Fields::default();
    for n in 0..9 {
        assert!(fields.write(&dom, called(&dom, &format!("t{n}")), big.clone()));
    }
    assert_eq!(fields.send(&dom, called(&dom, "t0")), None);
}

#[test]
fn a_secret_is_dots_on_both_sides_of_the_caret_and_without_it() {
    let body = "<input type=password name=p>";
    for focus in [None, Some(0), Some(3), Some(8)] {
        let (shown, _) = typed(body, |dom, fields| {
            let p = called(dom, "p");
            assert!(fields.write(dom, p, "abcdefgh".to_string()));
            fields.focus = focus.map(|at| (p, at));
        });
        let said = words(&shown.layout);
        assert_eq!(said.chars().filter(|&c| c == '•').count(), 8, "{said}");
        assert!(!said.chars().any(|c| c.is_ascii_alphabetic()), "{said}");
    }
}

#[test]
fn what_is_written_is_cut_to_the_width_the_field_comes_to_have() {
    let long = "abcdefghij".repeat(12);
    for style in ["width:100%", "max-width:90px", "flex:1;min-width:0"] {
        let body = format!(
            "<div style='width:120px;display:flex'><input name=a style='{style};border:0;color:#fe0000'></div>"
        );
        let (shown, px) = typed(&body, |dom, fields| {
            let a = called(dom, "a");
            assert!(fields.write(dom, a, long.clone()));
            fields.focus = Some((a, long.len()));
        });
        let wide = shown.layout.interactive[0].rect.w;
        let said = words(&shown.layout);
        assert!(said.ends_with('j') && said.len() < 30, "{style}: {said}");
        let of = |x: usize| (0..100).filter(|y| px[y * 200 + x] == 0xfe0000).count();
        let caret = (0..200).any(|x| of(x) >= 12 && x as i32 <= wide + 2 && x > 40);
        assert!(caret, "{style}: the caret");
    }
}

#[test]
fn an_area_with_a_set_height_shows_the_line_with_the_caret() {
    let text: String = (0..30).map(|n| format!("rad{n}\n")).collect::<String>() + "siste";
    let body = "<textarea name=t style='height:40px'></textarea>";
    let (shown, _) = typed(body, |dom, fields| {
        let t = called(dom, "t");
        assert!(fields.write(dom, t, text.clone()));
        fields.focus = Some((t, text.len()));
        fields.follow = true;
    });
    let said = words(&shown.layout);
    assert!(said.ends_with("siste") && !said.contains("rad10"), "{said}");
}

#[test]
fn words_fields_and_buttons_in_a_line_stand_on_the_same_line() {
    let body = "<label>a</label> <input size=2 value=b> <input size=2> <button>c</button>";
    let (shown, _) = typed(body, |_, _| {});
    let bases: Vec<i32> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Text { baseline, text, .. } if text.trim() != "" => Some(*baseline),
            _ => None,
        })
        .collect();
    assert!(
        bases.len() >= 3 && bases.iter().all(|&b| (b - bases[0]).abs() <= 1),
        "{bases:?}"
    );
}

#[test]
fn a_very_long_value_is_no_work_to_show() {
    for kind in ["text", "password"] {
        let body = format!("<input type={kind} name=a>");
        let long = "lang ".repeat(50_000);
        let at = Instant::now();
        let (shown, _) = typed(&body, |dom, fields| {
            let a = called(dom, "a");
            assert!(fields.write(dom, a, long.clone()));
            fields.focus = Some((a, long.len()));
        });
        assert!(words(&shown.layout).len() < 400, "{kind}");
        assert!(at.elapsed().as_secs() < 3, "{kind}: {:?}", at.elapsed());
    }
}

#[test]
fn many_forms_radios_and_labels_are_no_work_either() {
    let mut body = String::new();
    for n in 0..4000 {
        body.push_str(&format!(
            "<form id=f{n}></form><input type=radio name=r form=f{n} checked><label for=i{n}>a</label><input id=i{n}>"
        ));
    }
    let page = dom_of(&body);
    let dom = Dom::new(&page.root);
    let at = Instant::now();
    let fields = Fields::default();
    let mut ticked = 0;
    for n in 0..dom.nodes.len() {
        if dom.nodes[n].el.tag == "label" {
            assert!(fields::labelled(&dom, n).is_some());
        } else if dom.nodes[n].el.attr("checked").is_some() {
            ticked += usize::from(fields.is_ticked(&dom, n));
        }
    }
    assert_eq!(ticked, 4000);
    assert!(at.elapsed().as_secs() < 2, "{:?}", at.elapsed());
}

#[test]
fn a_picture_button_says_where_and_a_dead_tick_is_grey() {
    let page = dom_of("<form><input type=image name=kart></form>");
    let dom = Dom::new(&page.root);
    let sent = Fields::default().send(&dom, called(&dom, "kart")).unwrap();
    assert_eq!(sent.body, "kart.x=0&kart.y=0");
    let (_, px) = typed("<input type=checkbox checked disabled>", |_, _| {});
    assert_eq!(count(&px, 0x0b57d0), 0);
    assert!(count(&px, 0xa0a0a0) > 40);
}

#[test]
fn text_beside_a_full_area_stays_beside_it() {
    let many: String = (0..40).map(|n| format!("{n}\n")).collect();
    let low = |content: &str| {
        let body =
            format!("<p>Si <textarea rows=2 cols=3>{content}</textarea> <input type=submit></p>");
        let (shown, _) = typed(&body, |_, _| {});
        let rects: Vec<PxRect> = shown.layout.interactive.iter().map(|i| i.rect).collect();
        assert!(rects[1].y < rects[0].y + rects[0].h, "{rects:?}");
        (rects[1].y, shown.layout.height)
    };
    assert_eq!(low(""), low(&many));
    assert_eq!(low(""), low(&"langt ".repeat(2000)));
}

#[test]
fn an_area_holds_text_with_its_line_breaks_tags_and_signs() {
    let value = |html: &str| {
        let page = parse_page(html);
        let dom = Dom::new(&page.root);
        Fields::default().text(&dom, called(&dom, "t"))
    };
    assert_eq!(value("<textarea name=t>\r\nab\r\ncd</textarea>"), "ab\ncd");
    assert_eq!(value("<textarea name=t>\n\nfoo</textarea>"), "\nfoo");
    assert_eq!(
        value("<textarea name=t><b>fet</b> &amp; &lt;p><!-- k --></textarea><p>etter</p>"),
        "<b>fet</b> & <p><!-- k -->"
    );
}

#[test]
fn enter_sends_one_line_without_a_button_and_suggestions_are_not_sent() {
    let page = dom_of(
        "<form><input name=a><input name=b></form><form><input name=c></form>\
         <form><input name=d><datalist><input name=e value=1></datalist><select name=m multiple>\
         <option>x</option></select><button>ok</button></form>",
    );
    let dom = Dom::new(&page.root);
    let fields = Fields::default();
    assert_eq!(fields.send(&dom, called(&dom, "a")), None);
    assert!(fields.send(&dom, called(&dom, "c")).is_some());
    assert_eq!(fields.send(&dom, called(&dom, "d")).unwrap().body, "d=");
    assert_eq!(fields.choice(&dom, called(&dom, "m")), None);
    assert_eq!(
        fields::fitting(dom.nodes[called(&dom, "a")].el, "", "abc"),
        "abc"
    );
    let short = dom_of("<input name=s maxlength=3>");
    let dom = Dom::new(&short.root);
    let el = dom.nodes[called(&dom, "s")].el;
    assert_eq!(fields::fitting(el, "a", "😀x"), "😀");
    assert_eq!(fields::fitting(el, "ab", "😀"), "");
}

#[test]
fn fields_of_no_size_fill_their_cells_in_a_grid() {
    let wide = |columns: &str, w: i32| -> Vec<i32> {
        let body = format!(
            "<div style='display:grid;grid-template-columns:{columns};gap:10px;width:{w}px'>\
             <input name=a><input name=b><input name=c style='width:40px'></div>"
        );
        let (shown, _) = typed(&body, |_, _| {});
        let all = shown.layout.interactive.iter();
        all.map(|i| i.rect.w).collect()
    };
    assert_eq!(wide("1fr", 190), [190, 190, 48]);
    assert_eq!(wide("repeat(2, minmax(0, 1fr))", 190), [90, 90, 48]);
    // But a share alone is never narrower than the field is by itself.
    assert_eq!(wide("1fr 20px", 100)[0], 158);
}

#[test]
fn what_can_be_pressed_stands_in_the_order_of_the_page() {
    let body = "<style></style><form><div style='position:relative'><input name=user></div>\
                <div><input name=pw type=password></div><button>Go</button></form>";
    let (shown, _) = typed(body, |_, _| {});
    let tops: Vec<i32> = shown.layout.interactive.iter().map(|i| i.rect.y).collect();
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
}

#[test]
fn a_choice_is_as_wide_as_its_widest_and_odd_kinds_have_a_start() {
    let body = "<select name=s><option>a</option><option>en veldig lang en</option></select>";
    let wide = |step: bool| {
        let (shown, _) = typed(body, |dom, fields| {
            if step {
                fields.step(dom, called(dom, "s"), 1);
            }
        });
        shown.layout.interactive[0].rect.w
    };
    assert_eq!(wide(false), wide(true));
    let page = dom_of(
        "<form><input type=range name=r min=10 max=20><input type=color name=c>\
         <input type=email name=e value=' a@b.no '><input name=t value=' x '></form>",
    );
    let dom = Dom::new(&page.root);
    let sent = Fields::default().send(&dom, called(&dom, "t"));
    assert_eq!(sent, None);
    let sent = Fields::default().send(&dom, called(&dom, "c"));
    assert_eq!(sent, None);
    let page = dom_of(
        "<form><input type=range name=r min=10 max=20><input type=color name=c>\
         <input type=email name=e value=' a@b.no '><button>ok</button></form>",
    );
    let dom = Dom::new(&page.root);
    let sent = Fields::default().send(&dom, called(&dom, "r")).unwrap();
    assert_eq!(sent.body, "r=15&c=%23000000&e=a%40b.no");
}

#[test]
fn a_label_with_very_much_in_it_is_no_work() {
    let body = format!("<label>{}", "<span>a </span>".repeat(20_000));
    let at = Instant::now();
    let (_, _) = typed(&body, |_, _| {});
    assert!(at.elapsed().as_secs() < 8, "{:?}", at.elapsed());
}

#[test]
fn words_stand_in_the_middle_of_a_high_field_or_button() {
    let bodies = [
        "<input value=x style='min-height:48px;border:0'>",
        "<input type=submit value=x style='min-height:48px;border:0'>",
        "<button style='height:48px;border:0'>x</button>",
        "<div style='display:flex;height:48px'><input value=x style='border:0'></div>",
        "<div style='display:flex;height:48px'><input value=x style='border:0;display:block'></div>",
        "<div style='display:flex;height:48px'><button style='border:0'>x</button></div>",
        "<input value=x style='height:48px;border:0'>",
    ];
    for body in bodies {
        let (shown, _) = typed(body, |_, _| {});
        let at = shown.layout.paints.iter().find_map(|p| match p {
            Paint::Text { baseline, text, .. } if text == "x" => Some(*baseline),
            _ => None,
        });
        let at = at.expect(body);
        assert!((26..=34).contains(&at), "{body}: {at}");
    }
}

#[test]
fn a_chosen_option_that_cannot_be_taken_is_not_sent() {
    let page = dom_of(
        "<form><select name=a><option selected disabled value=velg>Velg</option><option>b</option>\
         </select><button>ok</button></form>",
    );
    let dom = Dom::new(&page.root);
    let sent = Fields::default().send(&dom, called(&dom, "a")).unwrap();
    assert_eq!(sent.body, "");
}

#[test]
fn a_cut_picture_shows_the_part_the_page_asks_for() {
    let pictures = Pictures::default();
    pictures.take("a.png", Some(picture_of(40, 10)));
    let at = |said: &str| {
        let css =
            format!("img {{ display:block; width:10px; height:10px; object-fit:cover; {said} }}");
        let shown = pictured(&css, "<img src=a.png>", &pictures);
        places(&shown)[0]
    };
    assert_eq!(at(""), (-15, 0, 40, 10));
    assert_eq!(at("object-position: left"), (0, 0, 40, 10));
    assert_eq!(at("object-position: right top"), (-30, 0, 40, 10));
    assert_eq!(at("object-position: 25% 0"), (-8, 0, 40, 10));
    assert_eq!(at("object-position: -5px center"), (-5, 0, 40, 10));
}

#[test]
fn a_tick_stays_a_small_square_whatever_the_page_says_of_inputs() {
    let style = "<style></style>";
    let css =
        "width:100%;padding:12px 20px;border:1px solid #c00;border-radius:4px;background:#0f0";
    for kind in ["checkbox", "radio"] {
        for said in ["", " checked", " disabled"] {
            let body = format!("{style}<input type={kind} style='{css}'{said}>");
            let (_, px) = typed(&body, |_, _| {});
            assert_eq!(
                count(&px, 0x00ff00) + count(&px, 0xcc0000),
                0,
                "{kind}{said}"
            );
            let inked: Vec<usize> = (0..px.len()).filter(|&n| px[n] != 0xffffff).collect();
            let columns = inked.iter().map(|n| n % 200);
            let (left, right) = (columns.clone().min(), columns.max());
            let (left, right) = (left.expect("seen"), right.expect("seen"));
            assert!(
                right - left < 14 && left > 80,
                "{kind}{said}: {left}..{right}"
            );
        }
    }
    // One the page draws by itself keeps what it says.
    let body =
        "<input type=checkbox style='appearance:none;width:30px;height:30px;background:#00ff00'>";
    let (_, px) = typed(body, |_, _| {});
    assert!(count(&px, 0x00ff00) > 700);
}

#[test]
fn the_words_of_an_empty_field_are_as_the_page_says() {
    let ink = |css: &str| {
        let body = "<input placeholder=Navn style='border:0'>";
        let shown = pictured(css, body, &Pictures::default());
        shown.layout.paints.iter().find_map(|p| match p {
            Paint::Text { color, text, .. } if text == "Navn" => Some(*color),
            _ => None,
        })
    };
    assert_eq!(ink(""), Some(Color::rgb(117, 117, 117)));
    let red = ink("input::placeholder { color: #f00 }");
    assert_eq!(red, Some(Color::rgb(255, 0, 0)));
    let own = "input { color: #061629 } ::placeholder { color: currentColor }";
    assert_eq!(ink(own), Some(Color::rgb(6, 22, 41)));
    assert_eq!(ink("::placeholder { opacity: 1 }"), ink(""));
    assert_eq!(ink("::placeholder { color: transparent }"), None);
    assert_eq!(ink("::-webkit-input-placeholder { opacity: 0 }"), None);
}

#[test]
fn an_option_with_a_label_and_no_value_sends_its_words() {
    let page = dom_of("<form><select name=s><option label=Vist> Skrevet </option></select></form>");
    let dom = Dom::new(&page.root);
    let sent = Fields::default().send(&dom, called(&dom, "s")).unwrap();
    assert_eq!(sent.body, "s=Skrevet");
}

#[test]
fn the_pages_own_marks_follow_what_the_user_has_ticked_and_chosen() {
    let body = "<input type=checkbox name=c checked><i></i>\
        <input type=radio name=r checked><i></i><input type=radio name=r><i></i>\
        <select name=s><option>a</option><option>b</option></select>\
        <input name=t placeholder=p><i></i>";
    let css = "i{display:inline-block;width:4px;height:4px;margin:0 2px}\
        input:checked+i{background:#fe0001} input:not(:checked)+i{background:#0100fe}\
        input:placeholder-shown+i{background:#00fe01}\
        input:not([type]):not(:placeholder-shown)+i{background:#fefe00}";
    let inks = |do_to: &dyn Fn(&Dom<'_>, &mut Fields)| {
        let root = parse_page(&format!("<!doctype html><html><body>{body}</body></html>")).root;
        let mut fields = Fields::default();
        do_to(&Dom::new(&root), &mut fields);
        let mut sheets = Sheets::default();
        sheets.add(css);
        let (fonts, pictures) = (Rc::default(), Pictures::default());
        let shown = show_filled(&root, &sheets, (&fonts, &pictures, &fields), 600, 100);
        let marks = shown.layout.paints.iter().filter_map(|p| match p {
            Paint::Box { rect, fill, .. } if rect.w == 4 && rect.h == 4 => Some(fill.0),
            _ => None,
        });
        marks.collect::<Vec<_>>()
    };
    let (on, off) = (Color::rgb(254, 0, 1), Color::rgb(1, 0, 254));
    let (empty, written) = (Color::rgb(0, 254, 1), Color::rgb(254, 254, 0));
    assert_eq!(inks(&|_, _| {}), [on, on, off, empty]);
    let after = inks(&|dom, fields| {
        fields.press(dom, called(dom, "c"));
        let second = called(dom, "r") + 2;
        fields.press(dom, second);
        assert!(fields.write(dom, called(dom, "t"), "x".to_string()));
    });
    assert_eq!(after, [off, off, on, written]);
}

#[test]
fn a_caret_moved_back_in_a_long_line_has_some_of_what_follows_in_sight() {
    let long = "abcdefghij".repeat(10);
    let body = "<input name=a style='width:100px'>";
    let (shown, _) = typed(body, |dom, fields| {
        let a = called(dom, "a");
        assert!(fields.write(dom, a, long.clone()));
        fields.focus = Some((a, 50));
    });
    let parts: Vec<i32> = shown
        .layout
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Text { width, .. } => Some(*width),
            _ => None,
        })
        .collect();
    assert!(parts.len() == 2 && parts[1] > 15, "{parts:?}");
}

#[test]
fn a_tick_the_page_draws_has_what_the_page_puts_in_it() {
    let css = ".c{appearance:none;width:20px;height:20px;margin:0}\
        .c:checked::after{content:'';display:block;width:8px;height:8px;margin:6px;background:#fe0001}";
    let marks = |said: &str| {
        let body = format!("<input type=checkbox class=c {said}>");
        let px = drawn(css, &body, (60, 40));
        (count(&px, 0xfe0001), count(&px, 0x767676))
    };
    assert_eq!(marks("checked"), (64, 0));
    assert_eq!(marks(""), (0, 0));
}

#[test]
fn what_has_the_keyboard_is_ringed_unless_the_page_says_no() {
    let ring =
        |css: &str, field: &str| {
            let body = format!("<div style='padding:8px'>{field}</div>");
            let root = parse_page(&format!("<!doctype html><html><body>{body}</body></html>")).root;
            let dom = Dom::new(&root);
            let at = (0..dom.nodes.len())
                .find(|&n| fields::control(dom.nodes[n].el).is_some())
                .expect("a field");
            let mut fields = Fields::default();
            fields.ringed = Some(at);
            let mut sheets = Sheets::default();
            sheets.add("body { margin: 0 }");
            sheets.add(css);
            let (fonts, pictures) = (Rc::default(), Pictures::default());
            let shown = show_filled(&root, &sheets, (&fonts, &pictures, &fields), 200, 100);
            shown.layout.paints.iter().any(
                |p| matches!(p, Paint::Box { lines, .. } if lines[0].0 == Color::rgb(11, 87, 208)),
            )
        };
    for field in [
        "<input type=checkbox>",
        "<button>ok</button>",
        "<select></select>",
    ] {
        assert!(ring("", field), "{field}");
        assert!(!ring("*:focus { outline: none }", field), "{field}");
    }
}

#[test]
fn an_area_of_no_size_fills_its_grid_cell_too() {
    let body = "<div style='display:grid;grid-template-columns:1fr;width:190px'><textarea></textarea></div>";
    let (shown, _) = typed(body, |_, _| {});
    assert_eq!(shown.layout.interactive[0].rect.w, 190);
}

#[test]
fn a_form_of_an_old_page_is_sent_in_its_letters() {
    let sent = |head: &str, form: &str| {
        let page = format!(
            "<html><head>{head}</head><body><form {form}><input name=q value='blåbær €π'>\
             <button name=go>Go</button></form></body></html>"
        );
        let root = parse_page(&page).root;
        let dom = Dom::new(&root);
        let fields = Fields::default();
        fields.send(&dom, called(&dom, "q")).expect("sent").body
    };
    let new = "q=bl%C3%A5b%C3%A6r+%E2%82%AC%CF%80&go=";
    // The euro has a place among the old letters; pi has none and goes as its number.
    let old = "q=bl%E5b%E6r+%80%26%23960%3B&go=";
    assert_eq!(sent("<meta charset=utf-8>", ""), new);
    assert_eq!(sent("<meta charset=ISO-8859-1>", ""), old);
    assert_eq!(sent("<meta charset=\"windows-1252\">", ""), old);
    let spelled = "<meta http-equiv=content-type content='text/html; charset=iso-8859-1'>";
    assert_eq!(sent(spelled, ""), old);
    // What the form asks for counts before what the page is written in.
    assert_eq!(
        sent("<meta charset=iso-8859-1>", "accept-charset=UTF-8"),
        new
    );
    assert_eq!(sent("", "accept-charset='iso-8859-1'"), old);
}

#[test]
fn z_index_means_nothing_to_a_box_that_stands_where_it_falls() {
    // As on a page of picture tiles: what is in a tile says it lies behind, but it is
    // not placed, so it is painted over the white of the box around it.
    let body = "<div style='position:relative;z-index:15'><div style='background:#ffffff;padding:10px'>\
        <div style='width:40px;height:40px;background:#fe0000;z-index:-1'></div></div></div>";
    assert_eq!(painted(&page("", body))(30, 30), (0xfe, 0, 0));
    // Placed, or laid out by a flex box, it does lie behind the white.
    let placed = body.replace("z-index:-1", "z-index:-1;position:relative");
    let laid = body.replace("padding:10px", "padding:10px;display:flex");
    for behind in [placed, laid] {
        assert_eq!(
            painted(&page("", &behind))(30, 30),
            (0xff, 0xff, 0xff),
            "{behind}"
        );
    }
}

#[test]
fn a_size_said_after_the_font_shorthand_stands() {
    // As a page that first sets everything to inherit, and then sizes its headings.
    let tall = |css: &str| {
        let shown = page(css, "<div class=t>ord</div>");
        shown.layout.height
    };
    let plain = tall("div { margin: 0 }");
    for css in [
        "div { font: inherit } .t { font-size: 3em }",
        ".t { font: inherit } .t { font-size: 48px }",
        ".t { font: 10px serif; font-size: 48px }",
    ] {
        assert!(tall(css) > plain + 20, "{css}: {} {plain}", tall(css));
    }
    // The shorthand's own size still counts when it comes last.
    assert_eq!(tall(".t { font-size: 48px } .t { font: inherit }"), plain);
}

#[test]
fn a_mute_picture_of_a_size_says_nothing_while_it_is_missing() {
    let said = |img: &str| {
        let shown = page("", &format!("<a href=/x>{img}</a> <span>ord</span>"));
        words(&shown.layout)
    };
    // A site's little sign beside a result: no name, and a size.
    let icon = "<img alt='' width=16 height=16 src=/a.ico>";
    assert!(!said(icon).contains("bilde"), "{}", said(icon));
    // Without a size, a picture that is a link must still leave something to click.
    assert!(said("<img alt='' src=/a.ico>").contains("bilde"));
    assert!(said("<img width=16 height=16 src=/a.ico>").contains("bilde"));
}

#[test]
fn a_width_is_counted_by_the_box_that_says_so() {
    // As a newspaper sizes its headlines: by the column, not by the window.
    let css = "body{margin:0}.col{width:300px;container-type:inline-size}\
        .col div{width:50cqw;height:10px;background:#123456}\
        .out{width:50cqw;height:10px;background:#654321}";
    let shown = sized(
        css,
        "<div class=col><div></div></div><div class=out></div>",
        800,
    );
    assert_eq!(one(&shown, "#123456").2, 150);
    // With no such box it is the window that counts.
    assert_eq!(one(&shown, "#654321").2, 400);
}

#[test]
fn a_line_that_may_not_be_broken_stays_so_when_its_spaces_are_kept() {
    // As a headline is set: in pieces that are boxes of their own.
    let css = "h2{margin:0;font-size:20px;width:60px;\
        white-space:nowrap;white-space-collapse:preserve}\
        span{display:inline-block;height:10px;width:50px;background:#123456}";
    let shown = sized(css, "<h2><span></span> <span></span></h2>", 800);
    let both = boxes(&shown, "#123456");
    assert_eq!(both.len(), 2);
    assert_eq!(both[0].1, both[1].1, "{both:?}");
    // And the space between them is there.
    assert!(both[1].0 > both[0].0 + 50, "{both:?}");
}

#[test]
fn what_measures_itself_by_a_box_does_not_make_the_box_wider() {
    // A column of a grid that holds a line sized by the column, not to be broken.
    let css = "body{margin:0}.row{display:flex;width:400px}.a{flex:1;container-type:inline-size}\
        .b{width:100px;height:10px;background:#654321}\
        .a div{width:900cqw;height:10px}.a p{margin:0;height:10px;width:100cqw;background:#123456}";
    let body = "<div class=row><div class=a><div></div><p></p></div><div class=b></div></div>";
    let shown = sized(css, body, 800);
    assert_eq!(one(&shown, "#123456").2, 300);
    assert_eq!(one(&shown, "#654321"), (300, 0, 100, 10));
}

#[test]
fn a_space_that_is_to_be_kept_is_kept_at_the_start_of_a_box() {
    let css = "h2{margin:0;font-size:20px;white-space:nowrap;white-space-collapse:preserve}\
        span{display:inline-block}b{display:inline-block;width:10px;height:10px;background:#123456}";
    let at = |said: &str| {
        let body = format!("<h2><span>{said}<b></b></span></h2>");
        one(&sized(css, &body, 800), "#123456").0
    };
    assert!(at(" ") > at(""), "{} {}", at(" "), at(""));
}

#[test]
fn nothing_lies_over_what_would_scroll_in_a_held_box() {
    // As a list of the latest news is held to its part of a side: it is scrolled there, and
    // what comes after comes right after.
    let css = ".r{max-height:100px;display:flex;flex-direction:column}\
        h2{margin:0;height:20px}.s{overflow-y:scroll}.s div{height:300px;background:#123456}\
        .after{height:10px;background:#654321}";
    let body = "<div class=r><h2></h2><div class=s><div></div></div></div><div class=after></div>";
    let shown = sized(css, body, 800);
    assert_eq!(one(&shown, "#654321").1, 100);
    let area = &shown.layout.areas[0];
    // The empty line over it gives way too, by as much of its own.
    assert_eq!((area.rect.y, area.rect.h, area.most.1), (6, 94, 206));
    // A folded menu stays folded, and a box that cuts off what is over does so.
    for (most, at) in [
        ("0;overflow:hidden", 0),
        ("100px;overflow:hidden", 100),
        ("0", 0),
    ] {
        let css = format!(
            ".m{{max-height:{most}}}.l{{overflow-y:auto}}.l div{{height:50px}}\
             .after{{height:10px;background:#654321}}"
        );
        let body = "<div class=m><div class=l><div></div><div></div></div></div>\
            <div class=after></div>";
        assert_eq!(one(&sized(&css, body, 800), "#654321").1, at, "{most}");
    }
}

#[test]
fn of_a_set_by_widths_one_wide_enough_is_taken() {
    let of = |attrs: &str| {
        let doc = parse_page(&format!("<img {attrs}>"));
        let img = doc.root.find_tag("img").expect("img");
        super::pictures::source(img, (800.0, 600.0)).map(String::from)
    };
    // As a newspaper has it: a tiny one in `src`, commas in the addresses.
    let set = "src='a?w=40' srcset='a?c=1,2&w=40 40w, a?w=720 720w, a?w=1440 1440w'";
    assert_eq!(of(set).as_deref(), Some("a?w=720"));
    assert_eq!(
        of("srcset='big 1440w, mid 720w, small 100w'").as_deref(),
        Some("mid")
    );
    assert_eq!(of("srcset='small 100w, mid 320w'").as_deref(), Some("mid"));
    // No space after the commas, which is as lawful.
    assert_eq!(
        of("srcset='a.jpg 320w,b.jpg 640w'").as_deref(),
        Some("b.jpg")
    );
    // A stand-in written into the set is not a picture of the page's.
    let waiting = "src=data:x data-src=real.jpg srcset='data:image/gif;base64,R0 1w'";
    assert_eq!(of(waiting).as_deref(), Some("real.jpg"));
    // Shown small, taken small.
    assert_eq!(
        of("srcset='a48 48w, a96 96w' sizes=48px").as_deref(),
        Some("a48")
    );
    // Sets that say how sharp, not how wide, leave `src` to be taken.
    assert_eq!(of("src=plain srcset='sharp 2x'").as_deref(), Some("plain"));
    assert_eq!(of("srcset='one 1x, two 2x'").as_deref(), Some("one"));
    assert_eq!(of("src=plain srcset='two 2x, one'").as_deref(), Some("one"));
}

#[test]
fn a_picture_with_more_sources_takes_the_first_that_fits() {
    let of = |inner: &str| {
        let fresh = Pictures::default();
        pictured("", &format!("<picture>{inner}</picture>"), &fresh);
        fresh.wants().unwrap_or_default().clone()
    };
    for (inner, taken) in [
        // A kind that cannot be read is passed over, and so is one for other windows.
        (
            "<source srcset=a.avif type=image/avif><source srcset=b.webp type=image/webp><img src=c.png>",
            "b.webp",
        ),
        (
            "<source media='(max-width: 500px)' srcset=a.png><source media='(min-width: 501px)' srcset='b.png 2x, c.png'><img src=d.png>",
            "c.png",
        ),
        ("<img src=a.png><source srcset=b.png>", "a.png"),
        ("<source type=image/png><img src=a.png>", "a.png"),
        (
            "<source srcset='a.png 300w, b.png 2000w' sizes='(min-width: 400px) 200px, 100vw'><img src=c.png srcset='d.png 2x'>",
            "a.png",
        ),
    ] {
        assert_eq!(of(inner), taken, "{inner}");
    }
}

#[test]
fn a_drawing_in_a_file_of_its_own_is_made_into_a_picture() {
    let file = "<?xml version='1.0'?><svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 20'>\
        <style>.a{fill:#123456}</style><rect class='a' width='20' height='20'/></svg>";
    let pix = super::out::drawn_file(file.as_bytes()).expect("a picture");
    // It says it is 40 wide, and has the pixels to be shown larger.
    assert_eq!((pix.wide, pix.w, pix.h), (40, 160, 80));
    let at = |x: i32, y: i32| pix.px[(y * pix.w + x) as usize];
    assert_eq!(at(40, 40), 0xff12_3456);
    // What is not drawn on is seen through.
    assert_eq!(at(120, 40) >> 24, 0);
    let large = "<svg width='9000' height='4500'><rect width='9' height='9'/></svg>";
    let pix = super::out::drawn_file(large.as_bytes()).expect("a picture");
    assert_eq!((pix.w, pix.h), (1200, 600));
    assert!(super::out::drawn_file(b"<html>no drawing</html>").is_none());
    assert!(super::out::drawn_file(&[0, 159, 146, 150]).is_none());
}

#[test]
fn a_picture_as_high_as_a_box_with_no_height_keeps_its_shape() {
    // As a newspaper has its pictures: all of a box that is only as high as they are.
    let pictures = Pictures::default();
    pictures.take("a.png", Some(picture_of(40, 20)));
    let css = ".w{width:100px}img{display:block;width:100%;height:100%}";
    for body in [
        "<div class=w><img src=a.png></div>",
        "<div class=w><img src=a.png width=2160 height=1648></div>",
    ] {
        let shown = pictured(css, body, &pictures);
        assert_eq!(places(&shown), [(0, 0, 100, 50)], "{body}");
    }
}

#[test]
fn a_picture_of_a_set_is_as_wide_as_the_page_says() {
    let pictures = Pictures::default();
    pictures.take("a96", Some(picture_of(96, 48)));
    pictures.take("a1200", Some(picture_of(1200, 600)));
    let of = |attrs: &str| {
        let body = format!("<img srcset='a96 96w, a1200 1200w' {attrs}>");
        places(&pictured("", &body, &pictures))[0]
    };
    assert_eq!(of("sizes='(min-width:600px) 96px, 48px'"), (0, 0, 96, 48));
    assert_eq!(of("sizes='(max-width:600px) 96px, 48px'"), (0, 0, 48, 24));
    assert_eq!(of("sizes=10vw"), (0, 0, 80, 40));
    // Nothing said: all of the window, as the standard has it.
    assert_eq!(of(""), (0, 0, 800, 400));
    // What the page's style says still counts most.
    assert_eq!(of("sizes=10vw style='width:200px'"), (0, 0, 200, 100));
}

type Tile = (PxRect, (i32, i32), (i32, i32), (i32, i32));

/// What is painted of the pictures behind boxes.
fn tiles(shown: &Shown) -> Vec<Tile> {
    let all = shown.layout.paints.iter().filter_map(|p| match p {
        Paint::Tiles {
            rect,
            size,
            step,
            begins,
            ..
        } => Some((*rect, *size, *step, *begins)),
        _ => None,
    });
    all.collect()
}

#[test]
fn pictures_stand_behind_boxes_as_the_page_says() {
    let of = |said: &str| {
        let mut sheets = Sheets::default();
        sheets.add_from(
            &format!(
                "body {{ margin: 0 }} div {{ width: 100px; height: 60px; padding: 10px;\
                 border: 5px solid #000; background: url(a.png) {said} }}"
            ),
            "https://x.no/s/a.css",
        );
        let doc = parse_page("<div></div>");
        let (fonts, pictures) = (Rc::default(), Pictures::default());
        let show = || show_with(&doc.root, &sheets, (&fonts, &pictures), 800, 600);
        show();
        let source = pictures.wants().expect("the picture is asked for");
        assert_eq!(source, "https://x.no/s/a.css\u{1}a.png");
        pictures.take(
            &source,
            Some(Pix {
                w: 40,
                h: 20,
                wide: 40,
                px: vec![0xff00_00ff; 800],
            }),
        );
        let all = tiles(&show());
        assert!(all.len() <= 1);
        all.first().copied()
    };
    let rect = PxRect::new;
    // From inside the lines, and on under them.
    let all = rect(0, 0, 130, 90);
    assert_eq!(of(""), Some((all, (40, 20), (40, 20), (-35, -15))));
    assert_eq!(
        of("no-repeat right 10px bottom 4px"),
        Some((rect(75, 61, 40, 20), (40, 20), (40, 20), (0, 0)))
    );
    assert_eq!(
        of("repeat-x 0 0 / 60px auto"),
        Some((rect(0, 5, 130, 30), (60, 30), (60, 30), (-55, 0)))
    );
    // 120 by 80 inside the lines: covered by 160 by 80, and held whole at 120 by 60.
    let cover = of("no-repeat center / cover").expect("it is there");
    assert_eq!((cover.1, cover.3), ((160, 80), (-15, 0)));
    let contain = of("no-repeat center / contain").expect("it is there");
    assert_eq!((contain.0, contain.1), (rect(5, 15, 120, 60), (120, 60)));
    assert_eq!(
        of("no-repeat content-box"),
        Some((rect(15, 15, 40, 20), (40, 20), (40, 20), (0, 0)))
    );
    // A whole number of them, larger or with room between.
    let round = of("round").expect("it is there");
    assert_eq!(round.1, (40, 20));
    assert_eq!(of("space 0 0 / 50px 30px").map(|t| t.2), Some((70, 50)));
}

#[test]
fn what_sticks_or_is_fixed_goes_along_with_the_window() {
    let css = "body { margin: 0 } .h { position: sticky; top: 10px; height: 20px; background: #0000fe }\
               .f { position: fixed; top: 300px; left: 0; width: 9px; height: 9px; background: #fe0000 }\
               section { height: 200px } main { height: 3000px }";
    let body = "<main><section><p style='height:50px;margin:0'></p><div class=h><a href=x>x</a></div></section>\
                <div class=f></div></main>";
    let mut shown = page(css, body);
    let link = |shown: &Shown| shown.layout.interactive[0].rect.y;
    let (begun, linked) = (one(&shown, BLUE).1, link(&shown));
    assert_eq!((begun, one(&shown, RED).1), (50, 300));
    for (down, sticky) in [
        (0, 50),
        (40, 50),
        (100, 110),
        (150, 160),
        (900, 180),
        (0, 50),
    ] {
        shown.layout.stick(down, 600);
        assert_eq!(one(&shown, BLUE).1, sticky, "{down}");
        assert_eq!(link(&shown) - linked, sticky - 50, "{down}");
        assert_eq!(one(&shown, RED).1, 300 + down, "{down}");
        assert!(!shown.layout.is_unstuck(down, 600));
        assert!(shown.layout.over(1, sticky + 1).is_some());
    }
}

#[test]
fn what_makes_no_sense_is_as_if_it_was_not_said() {
    let wide = |css: &str| {
        let css = format!("body {{ margin: 0 }} div {{ height: 9px; background: #0000fe; {css} }}");
        one(&page(&css, "<div></div>"), BLUE).2
    };
    assert_eq!(wide("width: 50px; width: -5px"), 50);
    assert_eq!(wide("width: 50px; width: 12 px"), 50);
    assert_eq!(wide("width: 50px; max-width: -1px"), 50);
    assert_eq!(wide("width: 50px; padding: 5px; padding: -5px"), 60);
    assert_eq!(
        wide("width: 50px; border-left: 5px solid; border-left: 1px 2px solid"),
        55
    );
    // A name said to be `initial` is none, and what is said instead of it counts.
    assert_eq!(wide("--w: 90px; --w: initial; width: var(--w, 40px)"), 40);
}

#[test]
fn scripts_are_told_how_an_element_looks() {
    use super::style::styled;
    let mut sheets = Sheets::default();
    sheets.add("main { color: #f00; cursor: help; cursor: boks; --a: 5px } p { margin: 1em; font-size: 20px; opacity: .5 }\
                p::before { content: 'x'; color: blue } .x { transition-duration: 2s; border: 2px dashed }");
    let mut doc = parse_page("<main><p class=x style='width: calc(50% - 4px)'>a</p></main>");
    numbered(&mut doc.root, &mut 0);
    let key = doc.root.find_tag("p").expect("it is there").key;
    let of = |beside| {
        styled(
            &doc.root,
            &sheets,
            &Rc::default(),
            (800, 600),
            (key, beside),
            &Rc::default(),
        )
        .expect("it")
    };
    let own = of(None);
    for (name, want) in [
        ("display", "block"),
        ("color", "rgb(255, 0, 0)"),
        ("cursor", "help"),
        ("--a", "5px"),
        ("margin-left", "20px"),
        ("font-size", "20px"),
        ("opacity", "0.5"),
        ("width", "calc(50% - 4px)"),
        ("transition-duration", "2s"),
        ("transition-delay", "0s"),
        ("border-top-style", "dashed"),
        ("border-top-width", "2px"),
        ("border-top-color", "rgb(255, 0, 0)"),
        ("background-color", "rgba(0, 0, 0, 0)"),
        ("z-index", "auto"),
    ] {
        assert_eq!(own.get(name).as_deref(), Some(want), "{name}");
    }
    assert_eq!(own.get("no-such-thing"), None);
    assert_eq!(
        of(Some(super::sheet::Beside::Before))
            .get("color")
            .as_deref(),
        Some("rgb(0, 0, 255)")
    );
}

#[test]
fn a_picture_gives_a_box_its_form() {
    // An icon written out in the sheet: its form, in the colour behind the box.
    let css = "body { margin: 0 } i { display: block; width: 40px; height: 20px; background-color: #00f;\
               -webkit-mask: url(\"data:image/svg+xml;utf8,<svg xmlns=\\\"http://www.w3.org/2000/svg\\\" width='20' height='20' fill='%23000'><path d='M0 0h20v20H0z'/></svg>\") no-repeat 20px 0 }";
    let mut sheets = Sheets::default();
    sheets.add(css);
    let doc = parse_page("<i></i>");
    let (fonts, pictures) = (Rc::default(), Pictures::default());
    let show = || show_with(&doc.root, &sheets, (&fonts, &pictures), 800, 600);
    // Until it is here nothing is seen of the box.
    assert!(
        show()
            .layout
            .paints
            .iter()
            .all(|p| matches!(p, Paint::Cut(_)))
    );
    let source = pictures.wants().expect("it is asked for");
    assert!(
        source.contains("xmlns=\"http") && source.ends_with("</svg>"),
        "{source}"
    );
    let file = super::letters::inside(&source).expect("it is written out");
    let pix = super::out::drawn_file(&file).expect("it is a drawing");
    assert!(pix.px.iter().all(|p| p >> 24 == 255), "drawn to its edges");
    assert!(pictures.take(&source, Some(pix)));
    let shown = show();
    let tile = shown.layout.paints.iter().find_map(|p| match p {
        Paint::Tiles { rect, tint, .. } => Some((*rect, *tint)),
        _ => None,
    });
    assert_eq!(
        tile,
        Some((PxRect::new(20, 0, 20, 20), Some(Color::rgb(0, 0, 255))))
    );
    let mut px = vec![0u32; 40 * 20];
    let mut c = zelqa_gfx::Canvas::new(&mut px, 40, 20).expect("a canvas");
    let light = zelqa_design::Appearance::Light.palette();
    crate::render::paint(
        &mut c,
        &shown.layout,
        light,
        Color::rgb(255, 255, 255),
        |_| None,
    );
    assert_eq!((px[5], px[30], px[19 * 40 + 39]), (0xff_ffff, 0xff, 0xff));
}

#[test]
fn addresses_are_read_as_sheets_write_them() {
    use super::pictures::{address, told};
    for (said, want) in [
        ("url(a.png)", "a.png"),
        ("no-repeat url( 'a b.png' ) 0 0", "a b.png"),
        (r#"url("a\"b\3c c\).png")"#, "a\"b<c).png"),
        (r"url(a\)b.png)", "a)b.png"),
    ] {
        assert_eq!(address(said).as_deref(), Some(want), "{said}");
    }
    assert_eq!(address("none"), None);
    let told = told(
        r#"url("a\"b.png"), url(data:x,y), url(c.png)"#,
        "http://x/s.css",
    );
    assert_eq!(
        told,
        "url(\"http://x/s.css\u{1}a\\\"b.png\"), url(data:x,y), url(http://x/s.css\u{1}c.png)"
    );
    assert_eq!(
        super::letters::inside("data:,a%20b%zz%C3%A5").as_deref(),
        Some("a b%zzå".as_bytes())
    );
}

#[test]
fn what_is_turned_is_seen_and_pressed_where_it_went() {
    let css = "body { margin: 0 } div { width: 40px; height: 20px; background: #fe0000 }\
               a { display: block; width: 40px; height: 20px }";
    let turned = |how: &str| {
        let css = std::format!("{css} div {{ margin: 40px; {how} }} body {{ height: 200px }}");
        sized(&css, "<div><a href=x></a></div>", 200)
    };
    let red = (0xfe, 0, 0);
    // A quarter round its middle, which is at 60, 50: 20 wide and 40 high.
    let shown = turned("transform: rotate(90deg)");
    let at = painted(&shown);
    assert_eq!(
        [at(60, 32), at(60, 68), at(52, 50), at(68, 50)],
        [red; 4],
        "it stands on its end"
    );
    for (x, y) in [(42, 50), (78, 50), (60, 27), (60, 72)] {
        assert_ne!(at(x, y), red, "nothing at {x}, {y}");
    }
    assert_eq!(
        shown.layout.interactive[0].rect,
        PxRect::new(50, 30, 20, 40)
    );
    assert!(
        shown
            .layout
            .places
            .iter()
            .any(|p| p.1 == PxRect::new(50, 30, 20, 40))
    );
    // Twice as large, from its corner; what is said by itself counts as well.
    for how in [
        "transform: scale(2); transform-origin: 0 0",
        "scale: 2; transform-origin: left top",
        "transform: matrix(2, 0, 0, 2, 0, 0); transform-origin: 0% 0%",
        "transform: translate(10px) scale(2) translate(-5px, 0); transform-origin: 0 0",
    ] {
        let shown = turned(how);
        let at = painted(&shown);
        assert_eq!([at(41, 41), at(118, 78)], [red; 2], "{how}");
        assert_ne!(at(122, 50), red, "{how}");
        let rect = shown.layout.interactive[0].rect;
        assert_eq!(rect, PxRect::new(40, 40, 80, 40), "{how}");
    }
    // What is not to be understood changes nothing, and what is only moved is not turned.
    for (how, x) in [
        ("transform: none", 40),
        ("transform: rotate(10)", 40),
        ("transform: scale(2) wrong(1)", 40),
        ("transform: translateX(50%)", 60),
        ("translate: 5px 0", 45),
    ] {
        let shown = turned(how);
        assert_eq!(one(&shown, "#fe0000"), (x, 40, 40, 20), "{how}");
        let turns = |p: &Paint| matches!(p, Paint::Turn(_));
        assert!(!shown.layout.paints.iter().any(turns), "{how}");
    }
    // Nothing is left of what has no size.
    let shown = turned("transform: scale(0)");
    assert_ne!(painted(&shown)(60, 50), red);
}

#[test]
fn what_is_turned_in_something_turned_goes_with_both() {
    // A half round twice is as it was, and what comes after is not turned.
    let css = "body { margin: 0 } div, i { width: 40px; height: 40px } i { display: block; height: 10px;\
               background: #00fe00 } .t { transform: rotate(180deg) } p { margin: 0; height: 10px; background: #0000fe }";
    let once = painted(&sized(css, "<div class=t><i></i></div><p></p>", 100));
    let twice = painted(&sized(
        css,
        "<div class=t><div class=t><i></i></div></div><p></p>",
        100,
    ));
    let (green, blue) = ((0, 0xfe, 0), (0, 0, 0xfe));
    assert_eq!((once(5, 35), twice(5, 5)), (green, green));
    assert_ne!(once(5, 5), green);
    assert_ne!(twice(5, 35), green);
    assert_eq!((once(90, 45), twice(90, 45)), (blue, blue));
    // Many deep, and with sizes no one can draw, it still ends.
    let mut deep = std::string::String::new();
    for _ in 0..60 {
        deep.push_str("<div style='transform: rotate(7deg) scale(1.5)'>");
    }
    drop(painted(&sized(css, &deep, 100)));
    for how in [
        "scale(1e30)",
        "rotate(1e30deg)",
        "matrix(0,1e9,1e9,0,1e9,-1e9)",
        "skew(90deg)",
    ] {
        let body = std::format!("<div style='transform: {how}'>a</div>");
        drop(painted(&sized(css, &body, 100)));
    }
}

#[test]
fn a_page_like_a_program_has_its_parts_as_high_as_the_window() {
    // A head, a side and a body that is scrolled, as mail and chats are made.
    let css = "html, body { height: 100% } #app { display: flex; flex-direction: column; height: 100% }\
               header { height: 50px; flex: none } #mid { display: flex; flex: 1; min-height: 0 }\
               aside { width: 100px } section { flex: 1; overflow-y: auto; background: #fe0000 }\
               footer { height: 40px; flex-shrink: 0; background: #0000fe } p { height: 2000px; margin: 0 }";
    let body = "<div id=app><header></header><div id=mid><aside></aside><section><p></p></section></div><footer></footer></div>";
    let shown = page(css, body);
    assert_eq!(one(&shown, "#fe0000"), (100, 50, 700, 510));
    assert_eq!(one(&shown, "#0000fe"), (0, 560, 800, 40));
    assert_eq!(shown.layout.height, 600);
    assert_eq!(shown.layout.areas[0].most, (0, 1490));
    // A window over the page that is no higher than it may be, with a body that gives way.
    for around in [
        "display: flex; flex-direction: column",
        "display: grid; grid-template-rows: auto minmax(0, 1fr); height: 300px",
    ] {
        let css = format!(
            ".m {{ max-height: 300px; {around} }} h2 {{ height: 60px; margin: 0; flex-shrink: 0 }}\
                   .b {{ overflow: auto; background: #fe0000 }} p {{ height: 900px; margin: 0 }}"
        );
        let shown = page(
            &css,
            "<div class=m><h2></h2><div class=b><p></p></div></div>",
        );
        assert_eq!(one(&shown, "#fe0000"), (0, 60, 800, 240), "{around}");
    }
    // What does not cut its content is never lower than it.
    let css = "main { display: flex; flex-direction: column; height: 100px } p { margin: 0; flex: 1 1 0; background: #fe0000 }\
               i { display: block; height: 80px } b { display: block; height: 5px }";
    let shown = page(css, "<main><p><i></i></p><p><b></b></p></main>");
    let each: Vec<i32> = boxes(&shown, "#fe0000").iter().map(|b| b.3).collect();
    assert_eq!(each, [80, 20]);
}

#[test]
fn lines_among_blocks_end_in_dots_and_code_is_not_broken() {
    let css = "div { width: 100px; white-space: pre; overflow: hidden; text-overflow: ellipsis } p { margin: 0 }";
    for body in [
        "<div>altfor lang til å få plass</div>",
        "<div>altfor lang til å få plass<p></p></div>",
    ] {
        let said = super::out::words(&page(css, body).layout);
        assert!(said.starts_with("altfor") && said.ends_with('…'), "{said}");
    }
    let high = |space: &str| {
        let css = std::format!("pre {{ width: 100px; margin: 0; white-space: {space} }}");
        page(&css, "<pre>en lang linje med kode\nto</pre>")
            .layout
            .height
    };
    assert!(high("pre") < high("pre-wrap"));
}

#[test]
fn signs_with_colours_stand_in_the_words_as_one_each() {
    use super::signs::{is_sign, mapped};
    let none = |_: char| false;
    let count = |text: &str| {
        let all = mapped(text, &none).unwrap_or_default();
        all.chars().filter(|c| is_sign(*c)).count()
    };
    // Faces, a hand with a shade, a family, flags, a key, and a heart that is said to be one.
    for (text, want) in [
        ("a😀b", 1),
        ("👋🏽", 1),
        ("👨\u{200d}👩\u{200d}👧\u{200d}👦", 1),
        ("🇳🇴🇸🇪", 2),
        ("1\u{fe0f}\u{20e3} 1", 1),
        ("❤\u{fe0f}", 1),
        ("🏳\u{fe0f}\u{200d}🌈!", 1),
        ("æøå 1#*", 0),
        ("❤\u{fe0e}", 0),
    ] {
        assert_eq!(count(text), want, "{text}");
    }
    assert_eq!(mapped("a 😀 b", &none).map(|t| t.chars().count()), Some(5));
    // One a font has is a letter, unless it is a sign by itself or is said to be.
    let has = |_: char| true;
    assert_eq!(mapped("❤ ☀", &has), None);
    assert!(mapped("⭐", &has).is_some());
    // A letter no language uses, written by the page, is not taken for one.
    assert!(
        !mapped("\u{100005}😀", &none)
            .expect("one")
            .starts_with(is_sign)
    );

    // On the page: pictures between the words, as wide as they are measured, in the link.
    let shown = page(
        "p { margin: 0; font-size: 20px }",
        "<p>is 🍦 og <a href=x>blå 🫐</a></p>",
    );
    let pictures: Vec<PxRect> = (shown.layout.paints.iter())
        .filter_map(|p| match p {
            Paint::Picture { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(pictures.len(), 2);
    assert!(
        pictures
            .iter()
            .all(|r| (24..=26).contains(&r.w) && r.h == 23)
    );
    let link = shown.layout.interactive.iter().map(|i| i.rect);
    let link = link.fold(0, |far, r| far.max(r.x + r.w));
    assert!((link - pictures[1].x - pictures[1].w).abs() <= 1);
    assert_eq!(super::out::words(&shown.layout).replace(' ', ""), "isogblå");
    let at = painted(&shown);
    let r = pictures[1];
    let (red, _, blue) = at(r.x + r.w / 2, r.y + r.h / 2);
    assert!(blue > red, "a blueberry is blue");
    // A line may be broken between them, and letters without spaces, but not before a stop.
    let css = "p { margin: 0; width: 60px; font-size: 20px }";
    let lines = |text: &str| page(css, &std::format!("<p>{text}</p>")).layout.height;
    let one = lines("a");
    assert!(lines("😀😀😀😀") > one);
    let words = super::out::words(&page("p { width: 1px }", "<p>日本。語</p>").layout);
    assert_eq!(words, "日本。語");
}

#[test]
fn all_languages_have_letters_and_go_the_way_they_are_written() {
    use super::letters::SYSTEM;
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/noto-world/"
    );
    // Laid out until all the fonts it asks for have come.
    let show = |body: &str, wide: i32| {
        let doc = parse_page(&format!(
            "<html><body style='margin:0'>{body}</body></html>"
        ));
        let mut sheets = Sheets::default();
        sheets.add("p { margin: 0; font-size: 20px }");
        let fonts = Rc::new(super::letters::Fonts::default());
        let mut asked = 0;
        loop {
            let shown = super::out::show_in(&doc.root, &sheets, &fonts, wide, 600);
            let Some(name) = fonts.wants() else {
                return (shown, asked);
            };
            assert_eq!(name.from, SYSTEM);
            let file = std::fs::read(format!("{folder}{}", name.source)).expect("a font");
            assert!(fonts.take(&name, Some(&file)));
            asked += 1;
        }
    };
    for (text, letters) in [
        ("日本語です", 5),
        ("你好世界", 4),
        ("안녕하세요", 5),
        ("Привет", 6),
        ("Καλημέρα", 8),
        ("สวัสดี", 6),
        ("नमस्ते", 6),
        ("გამარჯობა", 9),
    ] {
        let (shown, asked) = show(&format!("<p>{text}</p>"), 800);
        assert!(asked > 0, "{text}");
        assert_eq!(text.chars().count(), letters);
        for p in &shown.layout.paints {
            if let Paint::Text { text, own, .. } = p {
                let own = own.as_ref().expect("letters for it");
                let has = |c| zelqa_gfx::Typeface::has_glyph(own, c);
                assert!(text.chars().all(has), "{text}");
            }
        }
    }
    // Nothing is asked for that is not needed.
    assert_eq!(
        show("<p>Blåbærsyltetøy «på» brødskiva – 10 €</p>", 800).1,
        0
    );
    // From the right, also in the middle of what is not, with its brackets and numbers.
    let said = |body: &str| {
        let shown = show(body, 800).0;
        let mut each: Vec<(i32, String)> = (shown.layout.paints.iter())
            .filter_map(|p| match p {
                Paint::Text { text, x, .. } => Some((*x, text.clone())),
                _ => None,
            })
            .collect();
        each.sort();
        let text: String = each.iter().map(|e| e.1.as_str()).collect();
        (text, each[0].0)
    };
    let (text, x) = said("<p>a אב גד, b</p>");
    assert_eq!((text.as_str(), x), ("a דג בא, b", 0));
    let (text, x) = said("<p dir=rtl>אב (12%) <b>גד</b></p>");
    // The sign goes with its number, which goes to the right: see `testdata/ways.txt`.
    assert_eq!(text, "דג (12%) בא");
    assert!(x > 600, "{x}");
    assert_eq!(said("<p dir=rtl style='text-align: left'>אב</p>").1, 0);
}

#[test]
fn what_is_between_two_values_is_part_of_the_way() {
    use super::moves::between;
    let red = Ink::rgba(255, 0, 0, 255);
    let half = |name, a, b| between(name, a, b, 0.5, red);
    for (name, a, b, want) in [
        ("opacity", "0", "1", "0.5"),
        ("width", "10px", "30px", "20px"),
        ("width", "0", "3em", "1.5em"),
        ("width", "10%", "30px", "calc(10% * 0.5 + 30px * 0.5)"),
        ("color", "#000", "#ffffff", "rgb(128, 128, 128)"),
        (
            "color",
            "transparent",
            "currentcolor",
            "rgba(255, 0, 0, 0.5)",
        ),
        (
            "transform",
            "none",
            "scale(2) rotate(90deg)",
            "scale(1.5) rotate(45deg)",
        ),
        (
            "transform",
            "translate(10px, 0)",
            "none",
            "translate(5px, 0)",
        ),
        (
            "transform",
            "none",
            "matrix(3, 0, 0, 1, 8, 0)",
            "matrix(2, 0, 0, 1, 4, 0)",
        ),
        ("scale", "none", "3", "2"),
        ("translate", "none", "8px 4px", "4px 2px"),
        (
            "box-shadow",
            "none",
            "0 4px 8px #000",
            "0 2px 4px rgba(0, 0, 0, 0.5)",
        ),
        ("margin", "0 10px", "4px 20px", "2px 15px"),
        ("grid-template-rows", "0fr", "1fr", "0.5fr"),
        ("visibility", "hidden", "visible", "visible"),
        // One is undone while the other is done.
        (
            "transform",
            "translateX(8px)",
            "rotate(8deg)",
            "translatex(4px) rotate(4deg)",
        ),
    ] {
        assert_eq!(
            half(name, a, b).as_deref(),
            Some(want),
            "{name}: {a} to {b}"
        );
    }
    for (name, a, b) in [
        ("width", "auto", "30px"),
        ("max-height", "none", "30px"),
        ("margin", "0", "4px 20px"),
        ("display", "none", "block"),
    ] {
        assert_eq!(half(name, a, b), None, "{name}: {a} to {b}");
    }
    assert_eq!(
        between("width", "1px", "9px", 1.0, red).as_deref(),
        Some("9px")
    );
}

/// How far into it `css` has `#a`, at each of these times in milliseconds.
fn moved_at(css: &str, name: &str, times: &[f64]) -> Vec<String> {
    use super::moves::Moves;
    use super::style::styled;
    let mut sheets = Sheets::default();
    sheets.add(css);
    let mut doc = parse_page("<p id=a>a</p>");
    numbered(&mut doc.root, &mut 0);
    let key = doc.root.find_tag("p").expect("it is there").key;
    let moves = Rc::new(Moves::default());
    let each = times.iter().map(|at| {
        moves.set_now(1000.0 + at);
        let of = (key, None);
        let own = styled(&doc.root, &sheets, &Rc::default(), (800, 600), of, &moves);
        own.and_then(|s| s.get(name)).unwrap_or_default()
    });
    each.collect()
}

#[test]
fn an_animation_goes_through_its_steps_as_often_as_it_says() {
    let steps = "@keyframes m{from{width:0}50%{width:80px}to{width:100px}} p{width:7px;";
    let of = |how: &str, times: &[f64]| moved_at(&format!("{steps}{how}}}"), "width", times);
    assert_eq!(
        of("animation:m 1s linear", &[0.0, 250.0, 500.0, 750.0, 1000.0]),
        ["0px", "40px", "80px", "90px", "7px"]
    );
    // It waits, and what it holds before and after is as it says.
    assert_eq!(
        of(
            "animation:1s linear .5s m both",
            &[0.0, 499.0, 750.0, 9000.0]
        ),
        ["0px", "0px", "40px", "100px"]
    );
    assert_eq!(
        of("animation:m 1s linear 1s", &[0.0, 1250.0, 2000.0]),
        ["7px", "40px", "7px"]
    );
    assert_eq!(
        of(
            "animation:m 1s linear infinite alternate",
            &[0.0, 1000.0, 1500.0, 2250.0]
        ),
        ["0px", "100px", "80px", "40px"]
    );
    assert_eq!(
        of("animation:m 1s linear 1.5 reverse forwards", &[0.0, 9000.0]),
        ["100px", "80px"]
    );
    assert_eq!(
        of(
            "animation:m 1s steps(4) paused;animation-delay:-.35s",
            &[0.0, 700.0]
        ),
        ["40px", "40px"]
    );
    // What is weighed heavier than others is not moved, and one without steps is nothing.
    assert_eq!(
        of("animation:m 1s;width:9px!important", &[0.0, 500.0]),
        ["9px", "9px"]
    );
    assert_eq!(of("animation:other 1s", &[0.0, 500.0]), ["7px", "7px"]);
    // One that goes with scrolling has ended.
    assert_eq!(
        of("animation:m linear both;animation-timeline:view()", &[0.0]),
        ["100px"]
    );
    // A curve starts slowly and ends slowly.
    let all = of("animation:m 1s ease-in-out", &[0.0, 50.0, 250.0]);
    let px = |v: &String| v.trim_end_matches("px").parse::<f32>().expect("a length");
    assert!(px(&all[1]) < 2.0 && px(&all[2]) > 39.0, "{all:?}");
}

/// The colour at some points of a page 200 by 200 pixels large.
fn seen_at(body: &str, points: &[(usize, usize)]) -> Vec<u32> {
    let px = drawn("body{margin:0}", body, (200, 200));
    let each = points.iter().map(|(x, y)| px[y * 200 + x] & 0xff_ffff);
    each.collect()
}

/// Whether two colours are nearly the same.
fn like(a: u32, b: u32) -> bool {
    (0..3).all(|n| (a >> (8 * n) & 255).abs_diff(b >> (8 * n) & 255) <= 3)
}

#[test]
fn what_is_done_to_a_box_is_done_to_all_that_is_in_it() {
    let of = |style: &str, at: (usize, usize)| {
        let body = format!(
            "<div style='width:100px;height:100px;background:#6af;{style}'>\
             <p style='margin:0;width:50px;height:50px;background:#f00'></p></div>"
        );
        seen_at(&body, &[at])[0]
    };
    for (style, at, want) in [
        ("filter:grayscale(1)", (20, 20), 0x36_3636),
        ("filter:brightness(.5)", (80, 80), 0x33_5580),
        ("filter:invert(1)", (20, 20), 0x00_ffff),
        ("filter:opacity(.5)", (20, 20), 0xff_8080),
        ("filter:brightness(.5) invert(1)", (20, 20), 0x80_ffff),
        ("clip-path:circle(40px)", (4, 4), 0xff_ffff),
        ("clip-path:circle(40px)", (50, 80), 0x66_aaff),
        ("clip-path:polygon(0 0,100% 0,0 100%)", (90, 90), 0xff_ffff),
        ("clip-path:polygon(0 0,100% 0,0 100%)", (10, 10), 0xff_0000),
        ("clip-path:inset(10px 0 0 20px)", (15, 50), 0xff_ffff),
        ("clip-path:inset(10px 0 0 20px)", (30, 20), 0xff_0000),
        // One that cannot be read says nothing.
        ("filter:nonsense(3)", (20, 20), 0xff_0000),
        // The shadow of its own shape, beside it.
        ("filter:drop-shadow(30px 0 0 #00f)", (115, 50), 0x00_00ff),
    ] {
        let own = of(style, at);
        assert!(
            like(own, want),
            "{style} at {at:?}: {own:06x}, not {want:06x}"
        );
    }
    // Spread out, the edge is half of what it was, and far out there is nothing.
    let body =
        "<div style='margin:50px;width:100px;height:100px;background:#000;filter:blur(5px)'>";
    let all = seen_at(body, &[(100, 100), (50, 100), (30, 100)]);
    assert!(like(all[0], 0) && like(all[2], 0xff_ffff), "{all:06x?}");
    assert!((0x60..0xa0).contains(&(all[1] & 255)), "{all:06x?}");
}

#[test]
fn colours_go_together_with_what_is_behind() {
    let of = |mode: &str| {
        let body = format!(
            "<div style='background:#fc0;height:100px'><div style='background:#66a9ff;\
             width:50px;height:50px;mix-blend-mode:{mode}'></div></div>"
        );
        seen_at(&body, &[(20, 20)])[0]
    };
    for (mode, want) in [
        ("normal", 0x66_a9ff),
        ("multiply", 0x66_8700),
        ("screen", 0xff_eeff),
        ("darken", 0x66_a900),
        ("lighten", 0xff_ccff),
        ("difference", 0x99_23ff),
    ] {
        let own = of(mode);
        assert!(like(own, want), "{mode}: {own:06x}, not {want:06x}");
    }
    // What is behind a pane is changed, and nothing beside it.
    let body = "<div style='background:#f00;height:100px'><div style='width:50px;height:50px;\
        backdrop-filter:invert(1)'></div></div>";
    assert_eq!(seen_at(body, &[(20, 20), (80, 20)]), [0x00_ffff, 0xff_0000]);
}

#[test]
fn a_blend_may_go_round_a_point() {
    let body = "<div style='width:200px;height:200px;background:conic-gradient(#f00 0 25%,\
        #0f0 25% 50%,#00f 50% 75%,#000 75%)'>";
    let quarters = [(150, 50), (150, 150), (50, 150), (50, 50)];
    let want = [0xff_0000, 0x00_ff00, 0x00_00ff, 0];
    assert_eq!(seen_at(body, &quarters), want);
    // Turned a quarter, by degrees, and round another point.
    let body = "<div style='width:200px;height:200px;background:conic-gradient(from 90deg at 0 0,\
        #f00 45deg,#0f0 45deg)'>";
    assert_eq!(
        seen_at(body, &[(150, 50), (50, 150)]),
        [0xff_0000, 0x00_ff00]
    );
}

#[test]
fn words_in_drawings_are_written_where_they_say() {
    // How far left and right, and up and down, there is ink.
    let around = |inner: &str| {
        let px = drawn(
            "body{margin:0}",
            &format!("<svg width=200 height=200>{inner}</svg>"),
            (200, 200),
        );
        let inked = |n: &usize| px[*n] & 255 < 128;
        let all: Vec<usize> = (0..px.len()).filter(inked).collect();
        let xs = all.iter().map(|n| n % 200);
        let ys = all.iter().map(|n| n / 200);
        assert!(!all.is_empty(), "{inner}");
        (
            (xs.clone().min().unwrap(), xs.max().unwrap()),
            (ys.clone().min().unwrap(), ys.max().unwrap()),
        )
    };
    let ((left, right), (top, low)) = around("<text x=100 y=50>HHHH</text>");
    let wide = right - left;
    assert!((100..104).contains(&left) && (47..51).contains(&low) && top > 34);
    let ((left, right), _) = around("<text x=100 y=50 text-anchor=middle>HHHH</text>");
    assert!(
        100 - left <= wide / 2 + 3 && right - 100 <= wide / 2 + 3,
        "{left} {right}"
    );
    let ((_, right), _) = around("<text x=100 y=50 text-anchor=end>HH<tspan>HH</tspan></text>");
    assert!((95..101).contains(&right), "{right}");
    // Written upwards it is as high as it was wide.
    let ((left, right), (top, low)) =
        around("<text x=100 y=150 transform='rotate(-90 100 150)'>HHHH</text>");
    assert!((low - top).abs_diff(wide) <= 2 && right - left < 16 && low <= 151);
    let (_, (top, low)) = around("<text x=10 y=150 font-size=60>H</text>");
    assert!(low - top > 38, "{top} {low}");
}

#[test]
fn a_slider_goes_by_its_steps_between_its_ends() {
    let doc = dom_of("<input type=range min=10 max=20 step=2 value=11>");
    let dom = Dom::new(&doc.root);
    let at = dom
        .nodes
        .iter()
        .position(|n| n.el.tag == "input")
        .expect("it");
    let mut fields = Fields::default();
    let mut to = |how| {
        fields.slide(&dom, at, how);
        fields.text(&dom, at)
    };
    assert_eq!(to(Ok(0.0)), "10");
    assert_eq!(to(Ok(0.52)), "16");
    assert_eq!(to(Ok(1.0)), "20");
    assert_eq!(to(Err(1)), "20");
    assert_eq!(to(Err(-2)), "16");
    let (shown, _) = typed("<input type=range value=0>", |_, _| {});
    let left = shown.layout.paints.len();
    assert!(left > 0);
}

#[test]
fn the_name_of_a_box_stands_in_its_upper_line() {
    let px = drawn(
        "body{margin:0} fieldset{border:2px solid #f00;margin:0;width:150px} legend{color:#fff}",
        "<fieldset><legend>Navn</legend>x</fieldset>",
        (200, 200),
    );
    let rows: Vec<usize> = (0..60)
        .filter(|y| px[y * 200 + 5] & 0xff_ffff == 0xff_0000)
        .collect();
    let first = *rows.first().expect("an upper line");
    // Not at the top, and open where the name is.
    assert!((5..12).contains(&first), "{rows:?}");
    assert_eq!(px[first * 200 + 25] & 0xff_ffff, 0xff_ffff);
    assert_eq!(px[first * 200 + 120] & 0xff_ffff, 0xff_0000);
}

#[test]
fn boxes_stand_from_the_right_where_words_go_left() {
    let css = "body{margin:0} main{direction:rtl;width:300px} i{display:block;height:20px}\
               .a{background:#0000fe} .b{background:#00fe00}";
    for (how, a, b) in [
        ("display:flex", 260, 200),
        ("display:grid;grid-template-columns:40px 60px", 260, 200),
        ("", 260, 240),
    ] {
        let body = format!(
            "<main style='{how}'><i class=a style=width:40px></i><i class=b style=width:60px></i></main>"
        );
        let shown = page(css, &body);
        assert_eq!(
            (one(&shown, "#0000fe").0, one(&shown, "#00fe00").0),
            (a, b),
            "{how}"
        );
    }
    // A margin stays on its own side, and what is said of the start is on the right.
    let shown = page(
        css,
        "<main><i class=a style='width:40px;margin-right:7px'></i>\
         <i class=b style='margin-inline-start:9px'></i></main>",
    );
    assert_eq!(one(&shown, "#0000fe").0, 253);
    let (x, _, w, _) = one(&shown, "#00fe00");
    assert_eq!((x, w), (0, 291));
}

#[test]
fn what_is_to_be_as_at_first_is_so_also_for_one_side() {
    let css = "body{margin:0} p{margin:0 0 0 30px;padding:5px;border:2px solid #f00;height:20px;\
               background:#0000fe}";
    let of = |more: &str| {
        let shown = page(css, &format!("<p style='{more}'></p>"));
        one(&shown, "#0000fe")
    };
    assert_eq!(of("").0, 30);
    assert_eq!(of("margin-left:initial").0, 0);
    assert_eq!(of("margin-left:unset").0, 0);
    assert_eq!(of("").3 - of("padding-top:initial").3, 5);
    assert_eq!(of("").3 - of("border-top:unset").3, 2);
    // Handed down from the one around it, when that is asked for.
    let shown = page(
        css,
        "<p><b style='display:block;margin-left:inherit;height:4px;background:#00fe00'>",
    );
    assert_eq!(one(&shown, "#00fe00").0, 30 + 2 + 5 + 30);
}

#[test]
fn a_cell_may_cover_very_many_rows() {
    let css = "table { border-spacing: 0 } td { padding: 0; width: 30px; height: 10px } .b { background: #fe0000 }";
    let rows = |n: usize| "<tr><td>x".repeat(n);
    let table = |said: &str| {
        let body = format!(
            "<table><tr><td rowspan={said}>a<td>x{}<tr><td class=b>y</table>",
            rows(148)
        );
        one(&page(css, &body), RED).0
    };
    assert_eq!(table("150"), 30, "beside it to its last row");
    assert_eq!(table("149"), 0, "and under it after that");
    assert_eq!(table("0"), 30, "none said is all there are");
}

#[test]
fn boxes_of_any_size_end_somewhere() {
    let shown = page("", &"<p style='height:33554428px'>x</p>".repeat(12));
    assert!(shown.layout.height > 0);
    let row = "<b style='flex:0 0 33554428px'>x</b>".repeat(12);
    assert!(
        page("", &format!("<div style='display:flex'>{row}</div>"))
            .layout
            .height
            > 0
    );
}

#[test]
fn the_line_under_a_link_goes_on_between_what_is_in_it() {
    let shown = page("", "<a href=/x><b>en</b> <b>to</b></a> <b>tre</b>");
    let spaces = shown.layout.paints.iter().filter_map(|p| match p {
        Paint::Text {
            text, underline, ..
        } if text.trim().is_empty() => Some(*underline),
        _ => None,
    });
    assert_eq!(spaces.collect::<Vec<_>>(), [true, false]);
}

#[test]
fn sheets_read_by_themselves_come_to_the_same_as_all_read_at_once() {
    let all: [(&str, &str); 6] = [
        (
            "@layer low, high; @layer high { p { color: #010000 } } .a { margin-left: 3px }",
            "",
        ),
        (
            "@layer low { p { color: #020000; padding-left: 5px } } @media (min-width: 900px) { p { padding-left: 50px } }",
            "",
        ),
        (
            "@media (min-width: 100px) { .a { padding-left: 7px } } @property --x { syntax: '*'; inherits: false; initial-value: 9px }",
            "",
        ),
        (
            "p { margin-right: var(--x) } #b.a { color: #030000 } @-webkit-keyframes k { to { left: 1px } }",
            "",
        ),
        (
            "@keyframes k { to { left: 2px } } p:hover i { color: red } .a { margin-left: 4px }",
            "",
        ),
        (
            "@container (min-width: 100px) { p { border-top: 2px solid #040000 } } body { container-type: inline-size }",
            "",
        ),
    ];
    let body = "<p class=a id=b>x</p><p>y</p><p class=a>z</p>";
    let shown = |sheets: &Sheets| {
        let html = format!("<!doctype html><html><body>{body}</body></html>");
        let fonts = Rc::default();
        let pictures = Pictures::default();
        let root = parse_page(&html).root;
        format!(
            "{:?}",
            show_with(&root, sheets, (&fonts, &pictures), 800, 600)
                .layout
                .paints
        )
    };
    let mut shelf = super::sheet::Shelf::default();
    let texts = all.map(|(text, from)| (Rc::<str>::from(text), from));
    // Ever more of them, as scripts put them in, and then in another order.
    let mut orders: Vec<Vec<usize>> = (1..=all.len()).map(|n| (0..n).collect()).collect();
    orders.push(vec![3, 5, 0, 1, 4, 2]);
    for order in orders {
        let mut whole = Sheets::default();
        for &n in &order {
            whole.add_from(all[n].0, all[n].1);
        }
        let joined = shelf.together(order.iter().map(|&n| put(&texts[n].0, &[], "")));
        assert_eq!(shown(&joined), shown(&whole), "{order:?}");
    }
    // And any of them, over and over.
    let parts = [
        "@layer a, b.c; @layer b { p { color: #010000 } @layer d { .a { color: #020000 !important } } }",
        "@layer a { .a { color: #030000 !important; margin-left: 9px } @layer { p { margin-left: 2px } } p { top: 1px } }",
        "@layer { .a { padding-left: 4px } } @layer { p { padding-left: 6px !important } }",
        "p { padding-left: 1px; color: #040000 !important }",
        ".a { animation: k 1s paused; position: relative } @keyframes k { from { left: 7px } }",
        "@-webkit-keyframes k { from { left: 3px } }",
        "@keyframes k { from { left: 5px; top: 2px } }",
        "@property --w { syntax: '*'; inherits: false; initial-value: 11px } p { margin-right: var(--w, 1px) }",
        "@property --w { syntax: '*'; inherits: true; initial-value: 13px }",
        "@container (min-width: 300px) { .a { border-top: 2px solid #050000 } }",
        "@container big (min-width: 30px) { p { border-left: 3px solid #060000 } }",
        "body { container: big / inline-size } .a { & { color: #070000 } @media (max-width: 90px) { color: red } }",
        "@media (min-width: 100px) { @media (min-width: 900px) { p { color: #080000 } } p { padding-top: 5px } }",
        "body { container-type: inline-size; width: 500px } .a { padding-right: 20cqw; background: #0b0000 }",
        "@layer b.d { p { border-bottom: 1px solid #090000 !important } } #b { border-bottom: 2px solid #0a0000 !important }",
    ];
    let texts = parts.map(Rc::<str>::from);
    let mut seed = 7u32;
    let mut dice = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) as usize % n
    };
    for _ in 0..400 {
        let order: Vec<usize> = (0..2 + dice(7)).map(|_| dice(parts.len())).collect();
        let mut whole = Sheets::default();
        order.iter().for_each(|&n| whole.add(parts[n]));
        let joined = shelf.together(order.iter().map(|&n| put(&texts[n], &[], "")));
        assert_eq!(shown(&joined), shown(&whole), "{order:?}");
    }
}

/// A sheet as it stands on a page, in the shadows of `hosts` and under `when`.
fn put<'a>(text: &'a Rc<str>, hosts: &'a [u32], when: &'a str) -> super::sheet::Put<'a> {
    super::sheet::Put {
        text,
        from: "",
        hosts,
        within: [when].into_iter().filter(|w| !w.is_empty()).collect(),
    }
}

#[test]
fn layers_lie_in_each_other_and_what_is_important_counts_the_other_way() {
    let left = |css: &str| {
        let css = format!("{css} p {{ background: #fe0000; width: 10px; height: 5px }}");
        one(&page(&css, "<p class=m id=i></p>"), RED).2 - 10
    };
    // What stands in a layer itself counts over those in it, whatever the order.
    let css = "@layer a { @layer x { .m { padding-left: 5px } } .m { padding-left: 15px } }";
    assert_eq!(left(css), 15);
    let css = "@layer a { .m { padding-left: 15px } } @layer a.x { #i { padding-left: 5px } }";
    assert_eq!(left(css), 15);
    // Two of the same name in two others are two, and go with those.
    let css = "@layer a { @layer r { #i { padding-left: 1px } } } @layer b { @layer r { p { padding-left: 2px } } }\
               @layer a { @layer r { #i { padding-left: 3px } } }";
    assert_eq!(left(css), 2);
    let css = "@layer { .m { padding-left: 1px } } @layer { p { padding-left: 2px } }";
    assert_eq!(left(css), 2);
    // `!important`: the first layer wins, and one in a layer over one in none.
    let css = "@layer a, b; @layer b { .m { padding-left: 9px !important } } @layer a { p { padding-left: 8px !important } }\
               #i { padding-left: 7px !important }";
    assert_eq!(left(css), 8);
}

#[test]
fn a_sheet_counts_under_what_it_was_put_in_with() {
    let text = Rc::<str>::from("p { padding-left: 5px } @layer x { p { margin-left: 3px } }");
    let own = Rc::<str>::from("p { padding-left: 2px; background: #fe0000; height: 5px }");
    let html = "<!doctype html><body style='margin: 0'><p></p>";
    let root = parse_page(html).root;
    let with = |when: &str| {
        let mut shelf = super::sheet::Shelf::default();
        let sheets = shelf.together([put(&own, &[], ""), put(&text, &[], when)]);
        let given = (&Rc::default(), &Pictures::default());
        one(&show_with(&root, &sheets, given, 800, 600), RED)
    };
    let (full, none) = (with("").2, with("print").2);
    assert_eq!((with("").0, with("print").0), (3, 0));
    assert_eq!((full, none), (797, 800));
    for when in [
        "screen",
        "supports(top: 0)",
        "supports((top: 0) and (left: 0)) all",
        "layer(y)",
    ] {
        assert_eq!(with(when).0, 3, "{when}");
    }
    for when in [
        "supports(nix: 0)",
        "(max-width: 90px)",
        "supports(top: 0) print",
        "layer(y) print",
    ] {
        assert_eq!(with(when).0, 0, "{when}");
    }
}

#[test]
fn the_shelf_does_not_keep_what_a_page_no_longer_says() {
    let mut shelf = super::sheet::Shelf::default();
    let long = ".a { color: red } ".repeat(20_000);
    for n in 0..30 {
        let text = Rc::<str>::from(format!("{long} .b{n} {{ top: 0 }}"));
        shelf.together([put(&text, &[], "")]);
        assert!(
            shelf.held() < 2 * text.len() + (600 << 10),
            "{n}: {}",
            shelf.held()
        );
    }
}

#[test]
fn what_is_kept_of_how_elements_look_changes_nothing() {
    // The same fields from one time to the next, as in the app, and none kept at all.
    let fields = Fields::default();
    let fonts = Rc::default();
    let pictures = Pictures::default();
    let sheets_of = |more: &str| {
        let mut shelf = super::sheet::Shelf::default();
        let own = Rc::<str>::from(
            "p { color: #010000; margin: 2px } .a { --w: 9px; padding-left: var(--w) } .a i { color: inherit; font-size: 1.5em }\
             .b { color: #020000; font-size: 20px } p:nth-child(3n) { border-left: 1em solid #030000 } td { padding: 1px }",
        );
        shelf.together([put(&own, &[], ""), put(&Rc::from(more), &[], "")])
    };
    let mut seed = 11u32;
    let mut dice = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) as usize % n
    };
    for round in 0..60 {
        let mut body = String::new();
        for _ in 0..30 {
            let class = ["a", "b", "a b", ""][dice(4)];
            let style = ["", " style='color: #040000'", " style='width: 50%'"][dice(3)];
            let way = ["", " dir=rtl", " align=center"][dice(3)];
            body += &format!(
                "<p class='{class}'{style}{way}>x <i>y</i></p><table border={} width={}><tr><td class='{class}'>z</table>",
                dice(3),
                100 + 50 * dice(2)
            );
        }
        let root = parse_page(&format!(
            "<!doctype html><body class='{}'>{body}",
            ["a", "b"][dice(2)]
        ))
        .root;
        let more = [
            "",
            ".a { --w: 12px }",
            "@media (max-width: 700px) { p { color: #050000 } }",
            "html { font-size: 2em } td { margin: 1rem; width: 9vw }",
        ][dice(4)];
        let sheets = sheets_of(more);
        let wide = [800, 600][dice(2)];
        let paints = |fields: &Fields| {
            let shown =
                super::out::show_filled(&root, &sheets, (&fonts, &pictures, fields), wide, 600);
            format!("{:?}", shown.layout.paints)
        };
        assert_eq!(paints(&fields), paints(&Fields::default()), "{round}");
    }
}
